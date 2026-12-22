//! 行動パックの dialogue/*.json（minecraft:npc_dialogue の scenes）と /dialogue open・change、NPC の会話の画面（NpcDialogue 169・NpcRequest 98）。
//!
//! - /dialogue open <npc> <player> [scene]: その人に会話を開く。scene を書かなければ、change で決めたその NPC の場面。
//! - /dialogue change <npc> <scene> [players]: NPC の場面を変える（触ったときに開くもの）。players を書けば、その人の開いている画面も替える。
//! - 開くと NPC に HasNPC（39）・Actions（41、ボタンの JSON）をその人にだけ送ってから NpcDialogue（open）。
//! - 画面のボタン（NpcRequest の ExecuteAction）・開いた（ExecuteOpeningCommands）・閉じた（ExecuteClosingCommands）で、
//!   場面のコマンドを NPC を実行者として次の tick に動かす（@initiator は押した人の名前に置き換える）。開いていない場面の要求は無視する。
//! - ボタンの JSON は libNpcDialogue（PocketMine）と同じ形。BDS の実際の形は写していない。

use super::cmd_parse::Args;
use super::commands::{player_targets, syntax, targets, Ctx, Ent, Out, W};
use super::addon::{walk_json, Pack, J};
use crate::sv;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const ID_NPC_DIALOGUE: u32 = 169;
const ID_SET_ACTOR_DATA: u32 = 39;

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub npc_name: String,
    pub text: String,
    pub on_open: Vec<String>,
    pub on_close: Vec<String>,
    pub buttons: Vec<(String, Vec<String>)>,
}

static SCENES: OnceLock<HashMap<String, Scene>> = OnceLock::new();
/// NPC（モブの番号）→ 今の場面
static NPC_SCENE: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);
/// 開いている画面（人の runtime_id → NPC・場面）
static OPEN: Mutex<Option<HashMap<u64, (u64, String)>>> = Mutex::new(None);

/// 文字か rawtext（{"rawtext":[...]}）。rawtext はそのまま JSON の文字にして送る
fn text_of(v: &J) -> String {
    match v {
        J::String(s) => s.clone(),
        J::Null => String::new(),
        v => v.to_string(),
    }
}

fn cmds(v: &J) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

pub fn load(packs: &[Pack]) {
    let mut m = HashMap::new();
    for p in packs {
        for (_, j) in walk_json(&p.dir, "dialogue") {
            for s in j["minecraft:npc_dialogue"]["scenes"].as_array().into_iter().flatten() {
                let Some(tag) = s["scene_tag"].as_str() else { continue };
                m.entry(tag.to_string()).or_insert_with(|| Scene {
                    npc_name: text_of(&s["npc_name"]),
                    text: text_of(&s["text"]),
                    on_open: cmds(&s["on_open_commands"]),
                    on_close: cmds(&s["on_close_commands"]),
                    buttons: s["buttons"].as_array().into_iter().flatten().map(|b| (text_of(&b["name"]), cmds(&b["commands"]))).collect(),
                });
            }
        }
    }
    if !m.is_empty() {
        eprintln!("アドオン: 会話の場面 {}", m.len());
    }
    let _ = SCENES.set(m);
}

pub fn scene(tag: &str) -> Option<&'static Scene> {
    SCENES.get()?.get(tag)
}

/// 画面のボタンの JSON（BDS 1.26.66 から撮った形と同じ: ボタン（mode 0）→ 開いたとき（mode 2）→ 閉じたとき（mode 1）。
/// text はコマンドを 1 行ずつ「\n」で終えてつなげたもの・cmd_ver 42・type 1（コマンド））
fn action_json(s: &Scene) -> String {
    let one = |name: &str, c: &[String], mode: i32| {
        serde_json::json!({
            "button_name": name,
            "data": c.iter().map(|l| serde_json::json!({"cmd_line": l, "cmd_ver": 42})).collect::<Vec<_>>(),
            "mode": mode,
            "text": c.iter().map(|l| format!("{l}\n")).collect::<String>(),
            "type": 1,
        })
    };
    let mut v: Vec<serde_json::Value> = s.buttons.iter().map(|(name, c)| one(name, c, 0)).collect();
    if !s.on_open.is_empty() {
        v.push(one("", &s.on_open, 2));
    }
    if !s.on_close.is_empty() {
        v.push(one("", &s.on_close, 1));
    }
    serde_json::Value::Array(v).to_string()
}

fn packets(npc: u64, tag: &str, s: &Scene) -> [Vec<u8>; 2] {
    let aj = action_json(s);
    let meta = crate::proto::packets::packet(ID_SET_ACTOR_DATA, |w| {
        w.varu64(npc).varu32(2);
        // 39 HasNPC（byte 1）・41 Actions（文字）
        w.varu32(39).varu32(0).u8(1);
        w.varu32(41).varu32(4).string(&aj);
        w.varu32(0).varu32(0).varu64(0);
    });
    let open = crate::proto::packets::packet(ID_NPC_DIALOGUE, |w| {
        w.u64(npc).vari32(0).string(&s.text).string(tag).string(&s.npc_name).string(&aj);
    });
    [meta, open]
}

fn close_packet(npc: u64) -> Vec<u8> {
    crate::proto::packets::packet(ID_NPC_DIALOGUE, |w| {
        w.u64(npc).vari32(1).string("").string("").string("").string("");
    })
}

/// 画面を開く（ワールドの外からも。interact から）
pub fn open_for(w: &mut W, npc: u64, player: crate::nethernet::server::ConnId, tag: &str) -> bool {
    let Some(s) = scene(tag) else { return false };
    let Some(rt) = w.sessions.get(&player).map(|s| s.runtime_id) else { return false };
    for p in packets(npc, tag, s) {
        w.send(player, p);
    }
    OPEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(rt, (npc, tag.to_string()));
    true
}

/// /dialogue
pub fn command(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("open") => {
            // 合う相手がいなければ npcNotFound も（12/22 BDS）
            let Some(npcs) = targets(w, ctx, a, o, false) else { return o.err("commands.dialogue.npcNotFound", vec![]) };
            // NPC でない相手（プレイヤー等）は noNpcComponent（12/8 BDS で確かめた）
            let Some(Ent::Mob(npc)) = npcs.first().copied() else { return o.err("commands.dialogue.noNpcComponent", vec![]) };
            if w.type_id(Ent::Mob(npc)) != super::mobs::npc::ID && w.ents.mobs.list.get(&npc).is_some_and(|m| m.def().custom.is_none()) {
                return o.err("commands.dialogue.noNpcComponent", vec![]);
            }
            let Some(ps) = player_targets(w, ctx, a, o, false) else { return };
            let tag = a.next().or_else(|| NPC_SCENE.lock().unwrap().as_ref().and_then(|m| m.get(&npc).cloned()));
            // 場面なし: その NPC 自身の画面（BDS 1.26.70.3: NpcDialogue open・空の文字、commands.dialogue.success [人の名前]）
            let Some(tag) = tag else {
                if w.type_id(Ent::Mob(npc)) != super::mobs::npc::ID {
                    return o.err("commands.dialogue.invalidScene", vec![]);
                }
                for p in ps {
                    w.send(p, super::mobs::npc::dialogue_pk(npc as i64, 0));
                    let n = w.name(Ent::Player(p));
                    o.ok("commands.dialogue.success", sv![n]);
                }
                return;
            };
            let Some(tag) = Some(tag).filter(|t| scene(t).is_some()) else { return o.err("commands.dialogue.invalidScene", vec![]) };
            for p in ps {
                open_for(w, npc, p, &tag);
            }
            o.ok("commands.dialogue.success", sv![tag]);
        }
        Some("change") => {
            let Some(npcs) = targets(w, ctx, a, o, false) else { return };
            let Some(tag) = a.next() else { return syntax(a, o) };
            let has_npc = npcs.iter().any(|e| matches!(e, Ent::Mob(r) if w.type_id(*e) == super::mobs::npc::ID || w.ents.mobs.list.get(r).is_some_and(|m| m.def().custom.is_some())));
            if !has_npc {
                return o.err("commands.dialogue.noNpcComponent", vec![]);
            }
            if scene(&tag).is_none() {
                return o.err("commands.dialogue.invalidScene", vec![]);
            }
            let mobs: Vec<u64> = npcs.iter().filter_map(|e| if let Ent::Mob(r) = e { Some(*r) } else { None }).collect();
            if mobs.is_empty() {
                return o.err("commands.dialogue.invalidNpc", vec![]);
            }
            {
                let mut g = NPC_SCENE.lock().unwrap();
                let m = g.get_or_insert_with(HashMap::new);
                for r in &mobs {
                    m.insert(*r, tag.clone());
                }
            }
            if a.peek().is_some() {
                let Some(ps) = player_targets(w, ctx, a, o, false) else { return };
                for p in ps {
                    open_for(w, mobs[0], p, &tag);
                }
            }
            o.ok("commands.dialogue.success", sv![tag]);
        }
        _ => syntax(a, o),
    }
}

/// NPC に触った（minecraft:npc のある独自モブ。change で場面が決まっていれば開く）
pub fn scene_of(npc: u64) -> Option<String> {
    NPC_SCENE.lock().unwrap().as_ref()?.get(&npc).cloned()
}

/// 開くのを覚える（interact から。パケットは呼んだ側が送る）
pub fn open_packets(npc: u64, player_rt: u64, tag: &str) -> Option<[Vec<u8>; 2]> {
    let s = scene(tag)?;
    OPEN.lock().unwrap().get_or_insert_with(HashMap::new).insert(player_rt, (npc, tag.to_string()));
    Some(packets(npc, tag, s))
}

/// NpcRequest（npc.rs から）。場面が無ければ None（NPC 自身のボタンへ）。Some(Some) は閉じるパケット（ボタンを押したあと）
pub fn on_request(player_rt: u64, player_name: &str, npc: u64, req: u8, action: u8, scene_name: &str) -> Option<Option<Vec<u8>>> {
    // 開いている画面の NPC・場面。開いていなくても、その NPC の今の場面と合えば通す
    // （BDS は画面を開いていない人の NpcRequest でも、/dialogue change で決めた場面のコマンドを流した）
    let open = OPEN.lock().unwrap().as_ref().and_then(|m| m.get(&player_rt).cloned()).filter(|o| o.0 == npc);
    let tag = match open {
        Some((_, t)) => t,
        None => scene_of(npc)?,
    };
    if !scene_name.is_empty() && scene_name != tag {
        return Some(None);
    }
    let Some(s) = scene(&tag) else { return Some(None) };
    let who = if player_name.contains(' ') { format!("\"{player_name}\"") } else { player_name.to_string() };
    let run = |lines: &[String]| {
        for l in lines {
            super::mobs::custom::queue_cmd_pub(Some(super::mobs::custom::Id::M(npc)), &l.replace("@initiator", &who));
        }
    };
    match req {
        // ExecuteAction（ボタン）
        1 => {
            if let Some((_, c)) = s.buttons.get(action as usize) {
                run(c);
            }
            if let Some(m) = OPEN.lock().unwrap().as_mut() {
                m.remove(&player_rt);
            }
            return Some(Some(close_packet(npc)));
        }
        // ExecuteClosingCommands
        2 => {
            run(&s.on_close);
            if let Some(m) = OPEN.lock().unwrap().as_mut() {
                m.remove(&player_rt);
            }
        }
        // ExecuteOpeningCommands
        6 => run(&s.on_open),
        _ => {}
    }
    Some(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS 1.26.66 の NpcDialogue の action JSON（gt-join bpcap で testdata/bppack/dialogue/scene.json を開いて撮った）と同じ
    #[test]
    fn action_json_like_bds() {
        let s = Scene {
            npc_name: "Ducky".into(),
            text: "Hello new friend".into(),
            on_open: vec!["/say npc-opened".into()],
            on_close: vec!["/say npc-closed".into()],
            buttons: vec![("Take Gold?".into(), vec!["/say btn-@initiator".into()])],
        };
        let bds = r#"[{"button_name":"Take Gold?","data":[{"cmd_line":"/say btn-@initiator","cmd_ver":42}],"mode":0,"text":"/say btn-@initiator\n","type":1},{"button_name":"","data":[{"cmd_line":"/say npc-opened","cmd_ver":42}],"mode":2,"text":"/say npc-opened\n","type":1},{"button_name":"","data":[{"cmd_line":"/say npc-closed","cmd_ver":42}],"mode":1,"text":"/say npc-closed\n","type":1}]"#;
        assert_eq!(action_json(&s), bds);
    }
}
