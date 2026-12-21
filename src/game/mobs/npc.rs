//! NPC（minecraft:npc）と /dialogue（12/7）。
//!
//! BDS 1.26.66 で撮ったもの:
//! - /summon npc → AddActor minecraft:npc。名前（4）"NPC"、40（NPC_DATA・文字列）に npc.json の npc_data（skin_list）を入れる。
//! - npc.json: 当たり 0.6×2.1・look_at_player 6・damage_sensor all no（傷つかない）・fire_immune・nameable（名札で変えられない）。
//!   minecraft:health が無いので mobs.json から落ちる。ここで表を作る（防具立てを写し、考えは Still＝見るだけ）。
//! - /dialogue open <npc> <player> → NPCDialogue {EntityUniqueID: NPC の unique id（u64）, ActionType 0, 残りは空} と
//!   commands.dialogue.success [人の名前]。NPC でない → noNpcComponent。知らない scene → invalidScene（open・change とも）。
//!   karo は会話の場面（行動パックの dialogue/）を読まないので、scene を指定すると invalidScene になる。

use super::defs::{Brain, MobDef};

pub const ID: &str = "minecraft:npc";

/// BDS の AddActor の 40 そのまま（npc.json の npc_data を BDS が書き直した形）
pub const NPC_DATA: &str = r#"{"picker_offsets":{"scale":[1.70,1.70,1.70],"translate":[0,20,0]},"portrait_offsets":{"scale":[1.750,1.750,1.750],"translate":[-7,50,0]},"skin_list":[{"variant":0},{"variant":1},{"variant":2},{"variant":3},{"variant":4},{"variant":5},{"variant":6},{"variant":7},{"variant":8},{"variant":9},{"variant":10},{"variant":11},{"variant":12},{"variant":13},{"variant":14},{"variant":15},{"variant":16},{"variant":17},{"variant":18},{"variant":19},{"variant":25},{"variant":26},{"variant":27},{"variant":28},{"variant":29},{"variant":30},{"variant":31},{"variant":32},{"variant":33},{"variant":34},{"variant":20},{"variant":21},{"variant":22},{"variant":23},{"variant":24},{"variant":35},{"variant":36},{"variant":37},{"variant":38},{"variant":39},{"variant":40},{"variant":41},{"variant":42},{"variant":43},{"variant":44},{"variant":50},{"variant":51},{"variant":52},{"variant":53},{"variant":54},{"variant":45},{"variant":46},{"variant":47},{"variant":48},{"variant":49},{"variant":55},{"variant":56},{"variant":57},{"variant":58},{"variant":59}]}"#;

/// 表（防具立てを写す）
pub fn def(base: &MobDef) -> MobDef {
    let mut d = base.clone();
    d.id = ID.to_string();
    d.category = "creature".into();
    d.summonable = true;
    d.brain = Brain::Still;
    d.look = true;
    d.width = 0.6;
    d.height = 2.1;
    d.health = 20.0;
    d.init_health = 20.0;
    d.speed = 0.0;
    d.fire_immune = true;
    d.gravity = true;
    d.collide = true;
    d.loot = None;
    d.families = vec![];
    d
}

/// NPCDialogue（169）: unique id（u64 LE）・action（varint。0 開く・1 閉じる）・dialogue・scene・名前・action json
pub fn dialogue_pk(unique: i64, action: i32) -> Vec<u8> {
    crate::proto::packets::packet(169, |w| {
        w.u64(unique as u64).vari32(action).string("").string("").string("").string("");
    })
}

/// NPC の中身（BDS 1.26.70.3 の NBT: RawtextName・InterativeText（BDS の綴りのまま）・Actions。編集画面の NpcRequest で変わる）。
/// 撮ったもの（gt-join で /summon npc → NpcRequest、12/13）:
/// - AddActor: 39 HasNPC=1（byte）・40 NPC_DATA・41 Actions（文字）・100 台詞（文字）・112 名前（NameRawText）・2 Variant（見た目）。
///   4（NameTag）は "NPC" のまま。SetName で変わるのは 112 と NBT の RawtextName だけ（CustomName も "NPC" のまま）。
/// - SetName(3) → 112・SetSkin(4) → 2 と 40・SetInteractText(5) → 100・SetActions(0) → 41（JsonCpp の StyledWriter で書き直し、cmd_ver は 57）。
///   変えられるのはクリエイティブのオペレーターだけ（サバイバルの SetName は何も起きない）。
/// - ExecuteAction(1) → そのボタンのコマンド（@initiator は押した人）→ NpcDialogue close。ExecuteOpeningCommands(6)・ExecuteClosingCommands(2) → mode 2・1 のコマンド。
///   実行者の名前は NameTag（"NPC"）。
/// - 触る（InventoryTransaction の UseItemOnEntity）→ その人へ NpcDialogue open（空の文字）。クリエイティブでも同じ（編集画面かはクライアントが決める）。
/// - カーソルを合わせる → 触るボタンの文字: クリエイティブのオペレーターは action.interact.edit・ほかは action.interact.talk。
#[derive(Clone, Debug, Default)]
pub struct Npc {
    pub raw_name: String,
    pub interact: String,
    pub actions: String,
}

/// NpcRequest の届く距離（足元から NPC の位置まで）
pub const REACH: f32 = 13.5;

/// BDS の Actions の版（1.26.70.3 が書き直す cmd_ver）
pub const CMD_VER: i64 = 57;

/// SetActions の JSON を BDS と同じ形に書き直す（12/13 BDS 1.26.70.3 で確かめた）:
/// - 1 つずつ {button_name, data, mode, text, type} に作り直す。コマンドは text の行から作る（data は捨てる）。text は行ごとに「\n」で終える。
/// - text の無いものは、空のもの（button_name ""・data []・mode 1・text ""・type 1）になる。
/// - 読めない JSON は空の文字（41 も空になった）。
pub fn normalize_actions(s: &str) -> String {
    let Some(serde_json::Value::Array(list)) = parse_lenient(s) else { return String::new() };
    let out: Vec<serde_json::Value> = list
        .iter()
        .map(|e| {
            let Some(text) = e.get("text").and_then(|t| t.as_str()) else {
                return serde_json::json!({"button_name": "", "data": [], "mode": 1, "text": "", "type": 1});
            };
            let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).filter(|l| !l.is_empty()).collect();
            serde_json::json!({
                "button_name": e.get("button_name").and_then(|b| b.as_str()).unwrap_or(""),
                "data": lines.iter().map(|l| serde_json::json!({"cmd_line": l, "cmd_ver": CMD_VER})).collect::<Vec<_>>(),
                "mode": e.get("mode").and_then(|m| m.as_i64()).unwrap_or(0),
                "text": lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
                "type": e.get("type").and_then(|m| m.as_i64()).unwrap_or(1),
            })
        })
        .collect();
    styled(&serde_json::Value::Array(out))
}

/// JsonCpp のように、文字の中の生の改行・タブなど（制御文字）も受け付けて読む（BDS は "text":"/say a<改行>" を通した。serde_json は断る）
fn parse_lenient(s: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str(s) {
        return Some(v);
    }
    let mut o = String::with_capacity(s.len() + 16);
    let (mut in_str, mut esc) = (false, false);
    for c in s.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            } else if (c as u32) < 0x20 {
                o.push_str(&format!("\\u{:04x}", c as u32));
                continue;
            }
        } else if c == '"' {
            in_str = true;
        }
        o.push(c);
    }
    serde_json::from_str(&o).ok()
}

/// Actions の 1 つ（ExecuteAction の番号は、ボタン以外も含めた並びの番号）: (mode, コマンド)
pub fn action_at(actions: &str, idx: usize) -> Option<(i64, Vec<String>)> {
    let v = serde_json::from_str::<serde_json::Value>(actions).ok()?;
    let e = v.as_array()?.get(idx)?;
    Some((e["mode"].as_i64().unwrap_or(0), cmds_of(e)))
}

fn cmds_of(e: &serde_json::Value) -> Vec<String> {
    e["data"].as_array().into_iter().flatten().filter_map(|c| c["cmd_line"].as_str().map(String::from)).collect()
}

/// mode のもの全部のコマンド（1 閉じたとき・2 開いたとき）
pub fn mode_cmds(actions: &str, mode: i64) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(actions) else { return vec![] };
    v.as_array().into_iter().flatten().filter(|e| e["mode"].as_i64().unwrap_or(0) == mode).flat_map(cmds_of).collect()
}

/// SetSkin の番号 → Variant（NPC_DATA の skin_list の並び。範囲の外は変えない。BDS: 20 → 25・59 → 59・60 → 変わらない）
pub fn skin_variant(idx: u8) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(NPC_DATA).ok()?;
    v["skin_list"].as_array()?.get(idx as usize)?["variant"].as_i64().map(|x| x as i32)
}

/// JsonCpp の StyledWriter（BDS が NPC の Actions を書くときの形）: 字下げ 3・「 : 」・右の余白 74・最後に改行
pub fn styled(v: &serde_json::Value) -> String {
    let mut o = String::new();
    sw_value(v, &mut o, &mut String::new());
    o.push('\n');
    o
}

fn sw_quote(s: &str, o: &mut String) {
    o.push('"');
    for ch in s.chars() {
        match ch {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            // 制御文字は \u00XX。ASCII 以外はそのまま（BDS は「ボタンA」をそのまま書いた）
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
}

fn sw_scalar(v: &serde_json::Value, o: &mut String) {
    match v {
        serde_json::Value::Null => o.push_str("null"),
        serde_json::Value::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => o.push_str(&n.to_string()),
        serde_json::Value::String(s) => sw_quote(s, o),
        _ => {}
    }
}

fn sw_value(v: &serde_json::Value, o: &mut String, ind: &mut String) {
    match v {
        serde_json::Value::Object(m) => {
            if m.is_empty() {
                o.push_str("{}");
                return;
            }
            o.push('{');
            ind.push_str("   ");
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                o.push('\n');
                o.push_str(ind);
                sw_quote(k, o);
                o.push_str(" : ");
                sw_value(&m[*k], o, ind);
                if i + 1 < keys.len() {
                    o.push(',');
                }
            }
            ind.truncate(ind.len() - 3);
            o.push('\n');
            o.push_str(ind);
            o.push('}');
        }
        serde_json::Value::Array(a) => {
            if a.is_empty() {
                o.push_str("[]");
                return;
            }
            // 1 行に収まるか（JsonCpp の isMultilineArray: 入れ子の空でない配列・オブジェクトがある、または長さの合計が 74 以上なら複数行）
            let mut multi = a.len() * 3 >= 74 || a.iter().any(|c| matches!(c, serde_json::Value::Array(x) if !x.is_empty()) || matches!(c, serde_json::Value::Object(x) if !x.is_empty()));
            let mut parts = vec![];
            if !multi {
                let mut len = 2 + (a.len() - 1) * 2;
                for c in a {
                    let mut s = String::new();
                    sw_value(c, &mut s, &mut String::new());
                    len += s.len();
                    parts.push(s);
                }
                multi = len > 74;
            }
            if !multi {
                o.push_str("[ ");
                o.push_str(&parts.join(", "));
                o.push_str(" ]");
                return;
            }
            o.push('[');
            ind.push_str("   ");
            for (i, c) in a.iter().enumerate() {
                o.push('\n');
                o.push_str(ind);
                sw_value(c, o, ind);
                if i + 1 < a.len() {
                    o.push(',');
                }
            }
            ind.truncate(ind.len() - 3);
            o.push('\n');
            o.push_str(ind);
            o.push(']');
        }
        _ => sw_scalar(v, o),
    }
}

fn editor(s: &crate::game::session::Session) -> bool {
    s.game_mode == 1 && s.permission == crate::config::Permission::Operator
}

/// 触るボタンの文字（BDS 1.26.70.3: クリエイティブのオペレーターは編集・ほかは話す）
pub fn interact_text(s: &crate::game::session::Session) -> &'static str {
    if editor(s) { "action.interact.edit" } else { "action.interact.talk" }
}

/// 触った: 場面が決まっていればその画面、無ければ NpcDialogue open（空。BDS と同じ。編集画面か会話かはクライアントが決める）
pub fn interact(ents: &crate::game::entities::Entities, sessions: &std::collections::HashMap<crate::nethernet::server::ConnId, crate::game::session::Session>, id: crate::nethernet::server::ConnId, target: u64, out: &mut crate::game::players::Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    if !ents.mobs.list.get(&target).is_some_and(|m| m.def().id == ID) {
        return;
    }
    if let Some(p) = crate::game::cmd_dialogue::scene_of(target).and_then(|t| crate::game::cmd_dialogue::open_packets(target, s.runtime_id, &t)) {
        for b in p {
            out.push(id, b);
        }
        return;
    }
    out.push(id, dialogue_pk(target as i64, 0));
}

/// NpcRequest（98）: 0 SetActions・1 ExecuteAction・2 ExecuteClosingCommands・3 SetName・4 SetSkin・5 SetInteractText・6 ExecuteOpeningCommands
#[allow(clippy::too_many_arguments)]
pub fn on_request(
    ents: &mut crate::game::entities::Entities,
    sessions: &std::collections::HashMap<crate::nethernet::server::ConnId, crate::game::session::Session>,
    id: crate::nethernet::server::ConnId,
    npc: u64,
    req: u8,
    cmd: &str,
    action: u8,
    scene: &str,
    out: &mut crate::game::players::Outbox,
) {
    let Some(s) = sessions.get(&id) else { return };
    // スクリプトが開いた会話の画面（karo.display.npcDialogue。src/script/kdisplay.rs）
    if let Some(ps) = crate::script::kdisplay::npc_request(s.runtime_id, npc, req, action) {
        for p in ps {
            out.push(id, p);
        }
        return;
    }
    // /dialogue の場面（行動パックの dialogue/）が開いている・決まっている NPC のボタン・開いた・閉じた は cmd_dialogue
    if matches!(req, 1 | 2 | 6) {
        if let Some(r) = crate::game::cmd_dialogue::on_request(s.runtime_id, &s.identity.display_name, npc, req, action, scene) {
            if let Some(p) = r {
                out.push(id, p);
            }
            return;
        }
    }
    let Some(m) = ents.mobs.list.get_mut(&npc) else { return };
    if m.def().id != ID || m.dead.is_some() || s.dim != m.dim {
        return;
    }
    // 遠い人の要求は無視（BDS 1.26.70.3: 同じ高さで 13.25 は通り 13.5 は通らなかった。高さの違うときの測り方は未確認）
    let f = [s.position[0] - m.pos[0], s.position[1] - 1.62 - m.pos[1], s.position[2] - m.pos[2]];
    if f[0] * f[0] + f[1] * f[1] + f[2] * f[2] >= REACH * REACH {
        return;
    }
    let ed = editor(s);
    let n = m.npc.get_or_insert_with(|| Box::new(Npc { raw_name: m.name.clone().unwrap_or_default(), ..Default::default() }));
    let mut dirty = false;
    let mut run: Vec<String> = vec![];
    match req {
        0 if ed => {
            n.actions = normalize_actions(cmd);
            dirty = true;
        }
        3 if ed => {
            n.raw_name = cmd.to_string();
            dirty = true;
        }
        5 if ed => {
            n.interact = cmd.to_string();
            dirty = true;
        }
        // ボタン（並びの番号。ボタンなら画面を閉じる。開いた・閉じたときの物も番号で動く）
        1 => {
            if let Some((mode, c)) = action_at(&n.actions, action as usize) {
                run = c;
                if mode == 0 {
                    out.push(id, dialogue_pk(npc as i64, 1));
                }
            }
        }
        2 => run = mode_cmds(&n.actions, 1),
        6 => run = mode_cmds(&n.actions, 2),
        _ => {}
    }
    if req == 4 && ed {
        if let Some(v) = skin_variant(action) {
            m.variant = v;
            dirty = true;
        }
    }
    // 変わった値だけを SetActorData で周りへ（BDS 1.26.70.3: SetName → 112 だけ・SetSkin → 2 と 40 など。12/14 gt-join で確かめた）。
    // 前は meta_dirty で全部（4 NameTag="NPC" も）を送り直していて、クライアントが編集画面で変えた頭上の名前が "NPC" に戻っていた
    if let Some(p) = dirty.then(|| changed_packet(m, req)).flatten() {
        super::send_to_viewers(m, out, &p);
    }
    if dirty {
        m.persistent = true;
    }
    if !run.is_empty() {
        let who = &s.identity.display_name;
        let who = if who.contains(' ') { format!("\"{who}\"") } else { who.to_string() };
        for l in run {
            super::custom::queue_cmd_pub(Some(super::custom::Id::M(npc)), &l.replace("@initiator", &who));
        }
    }
}

/// NpcRequest で変えた値だけの SetActorData（BDS と同じ。0 SetActions → 41・3 SetName → 112・4 SetSkin → 2・40・5 SetInteractText → 100）
fn changed_packet(m: &super::Mob, req: u8) -> Option<Vec<u8>> {
    let n = m.npc.as_deref()?;
    // 書き方は Mob::write_meta と同じ
    let s = |w: &mut crate::proto::io::Writer, key: u32, v: &str| {
        w.varu32(key).varu32(4).u8(4).string(v);
    };
    Some(crate::proto::packets::packet(39, |w| {
        w.varu64(m.rid);
        match req {
            0 => {
                w.varu32(1);
                s(w, 41, &n.actions);
            }
            3 => {
                w.varu32(1);
                s(w, 112, &n.raw_name);
            }
            4 => {
                w.varu32(2);
                w.varu32(2).varu32(2).u8(2).vari32(m.variant);
                s(w, 40, NPC_DATA);
            }
            _ => {
                w.varu32(1);
                s(w, 100, &n.interact);
            }
        }
        super::custom::write_props(m, w);
        w.varu64(0);
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.70.3 が SetActions のあと 41 に入れたもの（12/13 gt-join で撮った）と同じ
    #[test]
    fn set_actions_like_bds() {
        let sent = r#"[{"button_name":"B1","data":[{"cmd_line":"/say btn1 @initiator","cmd_ver":42}],"mode":0,"text":"/say btn1 @initiator\n","type":1},{"button_name":"","data":[{"cmd_line":"/say opened","cmd_ver":42}],"mode":2,"text":"/say opened\n","type":1},{"button_name":"","data":[{"cmd_line":"/say closed","cmd_ver":42}],"mode":1,"text":"/say closed\n","type":1}]"#;
        let bds = "[\n   {\n      \"button_name\" : \"B1\",\n      \"data\" : [\n         {\n            \"cmd_line\" : \"/say btn1 @initiator\",\n            \"cmd_ver\" : 57\n         }\n      ],\n      \"mode\" : 0,\n      \"text\" : \"/say btn1 @initiator\\n\",\n      \"type\" : 1\n   },\n   {\n      \"button_name\" : \"\",\n      \"data\" : [\n         {\n            \"cmd_line\" : \"/say opened\",\n            \"cmd_ver\" : 57\n         }\n      ],\n      \"mode\" : 2,\n      \"text\" : \"/say opened\\n\",\n      \"type\" : 1\n   },\n   {\n      \"button_name\" : \"\",\n      \"data\" : [\n         {\n            \"cmd_line\" : \"/say closed\",\n            \"cmd_ver\" : 57\n         }\n      ],\n      \"mode\" : 1,\n      \"text\" : \"/say closed\\n\",\n      \"type\" : 1\n   }\n]\n";
        assert_eq!(normalize_actions(sent), bds);
        assert_eq!(action_at(bds, 0), Some((0, vec!["/say btn1 @initiator".to_string()])));
        assert_eq!(action_at(bds, 1), Some((2, vec!["/say opened".to_string()])));
        assert_eq!(action_at(bds, 3), None);
        assert_eq!(mode_cmds(bds, 2), vec!["/say opened"]);
        assert_eq!(mode_cmds(bds, 1), vec!["/say closed"]);
    }

    /// BDS: text の行からコマンドを作る・text の無いものは空（mode 1）・日本語はそのまま・読めないものは空
    #[test]
    fn set_actions_text_wins_like_bds() {
        let sent = r#"[{"button_name":"B","data":[{"cmd_line":"/say B","cmd_ver":42}],"mode":0,"text":"/say X\n","type":1},{"button_name":"D","data":[{"cmd_line":"/say D","cmd_ver":42}],"mode":0,"type":1},{"button_name":"C","mode":1,"text":"/say C1\n/say C2","type":1}]"#;
        let bds = "[\n   {\n      \"button_name\" : \"B\",\n      \"data\" : [\n         {\n            \"cmd_line\" : \"/say X\",\n            \"cmd_ver\" : 57\n         }\n      ],\n      \"mode\" : 0,\n      \"text\" : \"/say X\\n\",\n      \"type\" : 1\n   },\n   {\n      \"button_name\" : \"\",\n      \"data\" : [],\n      \"mode\" : 1,\n      \"text\" : \"\",\n      \"type\" : 1\n   },\n   {\n      \"button_name\" : \"C\",\n      \"data\" : [\n         {\n            \"cmd_line\" : \"/say C1\",\n            \"cmd_ver\" : 57\n         },\n         {\n            \"cmd_line\" : \"/say C2\",\n            \"cmd_ver\" : 57\n         }\n      ],\n      \"mode\" : 1,\n      \"text\" : \"/say C1\\n/say C2\\n\",\n      \"type\" : 1\n   }\n]\n";
        assert_eq!(normalize_actions(sent), bds);
        assert_eq!(mode_cmds(bds, 1), vec!["/say C1", "/say C2"]);
        assert!(normalize_actions(r#"[{"button_name":"ボタンA","mode":0,"text":"/say A","type":1}]"#).contains("\"button_name\" : \"ボタンA\""));
        assert_eq!(normalize_actions("abc"), "");
        // 文字の中の生の改行（BDS は通す。12/13 の試験の送り方）
        let raw = "[{\"button_name\":\"B1\",\"data\":[],\"mode\":0,\"text\":\"/say a\n/say b\n\",\"type\":1}]";
        assert_eq!(mode_cmds(&normalize_actions(raw), 0), vec!["/say a", "/say b"]);
        assert_eq!(skin_variant(20), Some(25));
        assert_eq!(skin_variant(59), Some(59));
        assert_eq!(skin_variant(60), None);
    }
}
