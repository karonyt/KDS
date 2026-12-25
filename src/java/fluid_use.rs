//! Java で水・溶岩を狙って使う物（JAVA-PARITY.md B7）。
//! Java のクライアントは水・溶岩を「ブロック」として狙わない（枠が無い）ので、バケツ・瓶・ボート・スイレンを水へ向けると
//! 位置の無い USE_ITEM で来る。統合版は水の位置への UseItem（ブロックをクリック）で来て、src/game/blocks の UseOn
//! （バケツ・瓶は ticking/use_item.rs、ボートは mobs/ride.rs、スイレンはふつうの設置）が処理する。
//! ここでは目から見ている向きへ 5 ブロックまでたどり、先に当たったのが液体なら、その位置の上の面への UseItem にする。
//! 固いブロックに先に当たったら何もしない（そのときクライアントは USE_ITEM_ON を送っている）。
//! 何を液体として狙うかは Java の各アイテムの ClipContext.Fluid に合わせた:
//! バケツは水・溶岩の源だけ（SOURCE_ONLY）、スイレンは水の源だけ、瓶・ボートは水ならどこでも（ANY）。
use crate::game::session::{Session, Shared};

/// 何を狙うか
#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// 水・溶岩の源（バケツ）
    AnySource,
    /// 水の源（スイレン）
    WaterSource,
    /// 水ならどこでも（瓶・ボート）
    Water,
}

fn want_of(item: &str) -> Option<Want> {
    let n = item.strip_prefix("minecraft:").unwrap_or(item);
    Some(match n {
        "bucket" => Want::AnySource,
        "lily_pad" | "waterlily" => Want::WaterSource,
        "glass_bottle" => Want::Water,
        _ if n.ends_with("_boat") || n.ends_with("_raft") || n == "boat" || n == "chest_boat" => Want::Water,
        _ => return None,
    })
}

/// 目から向きへたどって、狙っている液体の位置（なければ None）
pub(crate) fn target(s: &Session, shared: &Shared) -> Option<[i32; 3]> {
    let held = s.inv.held()?;
    let want = want_of(shared.tables.name(held.id))?;
    let w = shared.world()?;
    let (y, p) = (s.yaw.to_radians(), s.pitch.to_radians());
    let dir = [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let eye = crate::game::survival::eye_pos(s, shared);
    let mut last = [i32::MIN; 3];
    let mut t = 0.0f32;
    while t <= 5.0 {
        let q = [(eye[0] + dir[0] * t).floor() as i32, (eye[1] + dir[1] * t).floor() as i32, (eye[2] + dir[2] * t).floor() as i32];
        t += 0.05;
        if q == last {
            continue;
        }
        last = q;
        let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        if r == shared.air {
            continue;
        }
        let name = shared.blocks.by_hash(r).map(|b| b.name.as_str()).unwrap_or("");
        let water = matches!(name, "minecraft:water" | "minecraft:flowing_water");
        let lava = matches!(name, "minecraft:lava" | "minecraft:flowing_lava");
        if water || lava {
            let source = crate::game::blocks::state::get_i(&shared.blocks, r, "liquid_depth").unwrap_or(0) == 0;
            let hit = match want {
                Want::AnySource => source,
                Want::WaterSource => water && source,
                Want::Water => water,
            };
            if hit {
                return Some(q);
            }
            // 狙わない液体（流れている水など）は通り抜ける
            continue;
        }
        // 草・花などの枠の無いものは通り抜ける。固いブロックならそこで終わり
        if shared.tables.boxes(r, shared.air).is_empty() {
            continue;
        }
        return None;
    }
    None
}

/// USE_ITEM（手 0）で、液体を狙っていれば統合版と同じ「その位置の上の面をクリック」にして使う。使ったら true
pub(crate) fn use_on_fluid(s: &mut Session, shared: &Shared) -> bool {
    let Some(pos) = target(s, shared) else { return false };
    let held = s.inv.held().map(|h| crate::proto::packets::HeldItem { network_id: h.id, meta: h.meta, block_rid: h.block_rid }).unwrap_or(crate::proto::packets::HeldItem { network_id: 0, meta: 0, block_rid: 0 });
    let u = crate::proto::packets::UseItem { action: 0, pos, face: 1, hotbar: s.inv.held_slot as i32, held, block_rid: 0, player_pos: s.position, click: [0.5, 1.0, 0.5], trigger: 1, predicted: true };
    s.use_item(u, crate::game::session::UseVia::Packet, shared);
    true
}
