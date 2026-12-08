//! gametest の SimulatedPlayer（受け持ち 1）。通信の無い Session を sessions に入れて、ほかの人からは普通のプレイヤーに見せる。
//!
//! - 接続の番号は SIM_BASE から。送るパケットは宛先が無いので捨てられる（nethernet の send が知らない番号を無視する）。
//! - xuid は "sim.<名前>"（"." があるので player データを書かない）。抜けるときは state = Closed → main.rs が
//!   SIM_GONE を見て Disconnected と同じに片付ける（take_gone）。
//! - 動き・向きは JS（85-gametest.js）が tick ごとに決めて w1_sim_move で置く（Event::Moved でほかの人へ配る）。
//!   チャット・壊す・殴るは、本物のクライアントのパケットのあとと同じ Event を積む。

use super::*;
use crate::game::session::{Event, Session, State};
use std::sync::Mutex;

pub const SIM_BASE: ConnId = 1 << 62;

/// PersonaPieceType の名前（gametest の d.ts）→ 番号は protocol/skin.go の PieceType（Unknown が 0 なので +1）
const PIECE_TYPES: [&str; 25] = [
    "Skeleton", "Body", "Skin", "Bottom", "Feet", "Dress", "Top", "HighPants", "Hands", "Outerwear", "FacialHair", "Mouth", "Eyes", "Hair", "Hood", "Back", "FaceAccessory", "Head", "Legs",
    "LeftLeg", "RightLeg", "Arms", "LeftArm", "RightArm", "Capes",
];
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static GONE: Mutex<Vec<ConnId>> = Mutex::new(Vec::new());

/// main.rs の closing から（偽のプレイヤーを閉じた）。true なら偽のもの
pub fn closed(id: ConnId) -> bool {
    if id < SIM_BASE {
        return false;
    }
    GONE.lock().unwrap().push(id);
    true
}

/// main.rs から（Disconnected として片付ける番号）
pub fn take_gone() -> Vec<ConnId> {
    std::mem::take(&mut *GONE.lock().unwrap())
}

fn sess<'a>(w: &'a mut W, id: &str) -> Option<&'a mut Session> {
    let c = player_conn(w, id)?;
    if c < SIM_BASE {
        return None;
    }
    w.sessions.get_mut(&c)
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // 出す: 名前・次元・足もとの位置・ゲームモード → プレイヤーの id（出せなければ ""）
    o.set(
        "w1_sim_spawn",
        Function::new(ctx.clone(), |name: String, dim: i32, x: f64, y: f64, z: f64, mode: i32| -> String {
            with_w(|w| {
                let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let conn = SIM_BASE + n;
                let mut s = Session::new(w.shared.next_entity_id(), [x as f32, y as f32 + 1.62, z as f32]);
                s.identity.display_name = name.chars().take(32).collect();
                s.identity.xuid = format!("sim.{n}");
                s.identity.uuid = format!("00000000-0000-4000-8000-{:012x}", n);
                // 一覧（PlayerList）の項目は uuid で分かれる（0 のままだと 2 人目以降が 1 人目に重なる）
                s.uuid = crate::game::login::parse_uuid(&s.identity.uuid);
                s.skin = crate::proto::packets::Skin::blank();
                s.state = State::InGame;
                s.dim = dim;
                s.game_mode = mode;
                s.chunk_radius = 2;
                s.events.push(Event::Joined);
                let id = crate::script::player_id(&s);
                crate::script::events::bind_conn(conn, s.runtime_id);
                w.sessions.insert(conn, s);
                id
            })
            .unwrap_or_default()
        })?,
    )?;
    // 動かす: 足もとの位置・向き（yaw・pitch）・地面にいるか
    o.set(
        "w1_sim_move",
        Function::new(ctx.clone(), |id: String, x: f64, y: f64, z: f64, yaw: f64, pitch: f64| -> bool {
            with_w(|w| {
                let Some(s) = sess(w, &id) else { return false };
                s.position = [x as f32, y as f32 + 1.62, z as f32];
                s.yaw = yaw as f32;
                s.head_yaw = yaw as f32;
                s.pitch = pitch as f32;
                s.events.push(Event::Moved);
                true
            })
            .unwrap_or(false)
        })?,
    )?;
    // そのほか（op: chat・break・attack・interact・skin・disconnect・respawn）
    o.set(
        "w1_sim_act",
        Function::new(ctx.clone(), |id: String, op: String, arg: String| -> bool {
            with_w(|w| {
                let target_rid = if op == "attack" || op == "interact" { st(|x| x.rid_of.get(&arg).copied()).flatten().or_else(|| arg.parse().ok()) } else { None };
                let shared = w.shared;
                let Some(s) = sess(w, &id) else { return false };
                match op.as_str() {
                    "chat" => {
                        s.events.push(Event::Chat(arg.chars().take(256).collect()));
                        true
                    }
                    "break" => {
                        let v: Vec<i32> = arg.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        if v.len() != 3 {
                            return false;
                        }
                        s.events.push(Event::Break([v[0], v[1], v[2]]));
                        true
                    }
                    "attack" => match target_rid {
                        Some(r) => {
                            s.events.push(Event::Attack(r, None));
                            true
                        }
                        None => false,
                    },
                    // 実体を使う（右クリック: 手なずける・餌・乗る・取引の画面など。InventoryTransaction の OnEntity の 0 と同じ）
                    "interact" => match target_rid {
                        Some(r) => {
                            s.events.push(Event::Interact(r, None));
                            true
                        }
                        None => false,
                    },
                    "respawn" => {
                        if !s.dead {
                            return false;
                        }
                        s.dead = false;
                        s.health = 20.0;
                        s.body.reset();
                        let (d, spawn) = crate::game::sleep::respawn_target(s, shared);
                        if s.dim != d {
                            s.change_dimension(shared, d, spawn, true);
                        }
                        s.teleport(spawn);
                        s.events.push(Event::Respawned);
                        true
                    }
                    // 着せ替え（setSkin）: arg は {"arm":"Slim"|"Wide","color":[r,g,b](0〜1),"pieces":[{id,type,packId,productId,isDefaultPiece}]}
                    "skin" => {
                        let j: serde_json::Value = serde_json::from_str(&arg).unwrap_or_default();
                        let mut sk = crate::proto::packets::Skin::blank();
                        let slim = j["arm"].as_str() == Some("Slim");
                        sk.arm_size = if slim { 0 } else { 1 };
                        if slim {
                            sk.resource_patch = br#"{"geometry":{"default":"geometry.humanoid.customSlim"}}"#.to_vec();
                        }
                        if let Some(c) = j["color"].as_array() {
                            let ch = |i: usize| (c.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
                            sk.skin_colour = 0xFF00_0000 | ch(0) << 16 | ch(1) << 8 | ch(2);
                        }
                        for p in j["pieces"].as_array().into_iter().flatten() {
                            let kind = PIECE_TYPES.iter().position(|t| Some(*t) == p["type"].as_str()).map(|i| i as u32 + 1).unwrap_or(0);
                            sk.persona_pieces.push(crate::proto::packets::PersonaPiece {
                                id: p["id"].as_str().unwrap_or("").to_string(),
                                kind,
                                pack: crate::game::login::parse_uuid(p["packId"].as_str().unwrap_or("")),
                                default: p["isDefaultPiece"].as_bool().unwrap_or(false),
                                product: p["productId"].as_str().unwrap_or("").to_string(),
                            });
                        }
                        sk.persona = !sk.persona_pieces.is_empty();
                        s.skin = sk;
                        s.list_pk = std::sync::OnceLock::new();
                        // 着せ替えと同じ道で、ほかの人へ PlayerSkin と一覧の項目を送り直す（skins_bridge）
                        crate::game::skins_bridge::schedule(s.uuid, std::time::Duration::ZERO);
                        true
                    }
                    "disconnect" => {
                        s.close_reason = Some("simulated player disconnected".into());
                        s.state = State::Closed;
                        true
                    }
                    _ => false,
                }
            })
            .unwrap_or(false)
        })?,
    )?;
    Ok(())
}
