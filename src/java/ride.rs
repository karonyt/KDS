//! Java の人が乗る（馬・ロバ・ラバ・ブタ・ストライダー・ボート・トロッコ）。乗る・降りる・動かすは統合版と同じ処理（game/mobs/ride.rs）へ渡す。
//! - 乗る: 触る（INTERACT → Event::Interact）。統合版と同じ。
//! - 動かす: Java の乗り物はクライアントが動かす（MOVE_VEHICLE: 位置 f64×3・向き f32×2・地面 bool）→ Event::VehicleMove（統合版の MoveActorAbsolute と同じ）。
//!   サーバーが動かす乗り物（トロッコ・ブタ）は PLAYER_INPUT の前後左右を統合版の MoveVector（x 左右・y 前後）にする。
//! - 降りる: PLAYER_INPUT のしゃがむを押したとき → Event::Dismount。
//! - 見せる: 誰が何に乗っているか（Session.body.riding）を SET_PASSENGERS（乗り物・乗る人の並び）で送る。
use super::codec::{R, W};
use super::data::JavaData;
use super::fast::FastMap;
use crate::game::session::{Event, Session};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;
use std::io;

/// その tick の「乗り物 → 乗っている人」（全員で 1 回だけ作る）
pub(crate) fn riders(sessions: &HashMap<ConnId, Session>) -> FastMap<u64, Vec<i32>> {
    let mut m: FastMap<u64, Vec<i32>> = FastMap::default();
    for o in sessions.values() {
        if let Some((v, _, _)) = o.body.riding {
            m.entry(v).or_default().push(super::ents::eid(o.runtime_id));
        }
    }
    for v in m.values_mut() {
        v.sort_unstable();
    }
    m
}

/// SET_PASSENGERS: 見えている乗り物の乗る人が変わったら送る
/// seats: 独自の乗り物の席（ents::seat_points の見えない item_display）の数。席があれば、並び（ents::add_mob_riders の席の枠）の
/// i 番目の人を i 番目の席へ乗せる（空いた枠は ents::SEAT_EMPTY）。枠のあとの人（席の分からない人）は乗り物そのものへ
pub(crate) fn sync(sent: &mut FastMap<u64, Vec<i32>>, riders: &FastMap<u64, Vec<i32>>, tracked: &dyn Fn(u64) -> bool, seats: &dyn Fn(u64) -> u8, data: &JavaData) -> Vec<W> {
    let mut out = vec![];
    let pk = |v: u64, list: &[i32]| {
        let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SET_PASSENGERS"));
        w.varint(super::ents::eid(v)).varint(list.len() as i32);
        for p in list {
            w.varint(*p);
        }
        w
    };
    for (v, list) in riders {
        if !tracked(*v) {
            continue;
        }
        if sent.get(v) != Some(list) {
            let n = seats(*v) as usize;
            if n == 0 {
                out.push(pk(*v, list));
            } else {
                let at = |l: Option<&Vec<i32>>, i: usize| l.and_then(|l| l.get(i).copied()).filter(|p| *p != super::ents::SEAT_EMPTY);
                let old = sent.get(v);
                for i in 0..n {
                    let now = at(Some(list), i);
                    if old.is_none() || at(old, i) != now {
                        out.push(pk(super::ents::seat_id(*v, i) as u64, now.as_slice()));
                    }
                }
                let rest = |l: &Vec<i32>| l.get(n..).unwrap_or(&[]).to_vec();
                if old.is_none_or(|o| rest(o) != rest(list)) {
                    out.push(pk(*v, &rest(list)));
                }
            }
            sent.insert(*v, list.clone());
        }
    }
    let gone: Vec<u64> = sent.keys().copied().filter(|v| !riders.contains_key(v) || !tracked(*v)).collect();
    for v in gone {
        sent.remove(&v);
        if tracked(v) {
            for i in 0..seats(v) as usize {
                out.push(pk(super::ents::seat_id(v, i) as u64, &[]));
            }
            out.push(pk(v, &[]));
        }
    }
    out
}

/// PLAYER_INPUT（forward 1・backward 2・left 4・right 8・jump 16・shift 32・sprint 64）
pub(crate) fn input(s: &mut Session, f: u8) {
    let was = s.body.sneaking;
    // inputpermission: しゃがむ・降りるを止めている
    let f = if super::input::sneak_locked(s) || (s.body.riding.is_some() && super::input::dismount_locked(s)) { f & !0x20 } else { f };
    if std::env::var_os("KARO_JAVA_DEBUG").is_some() {
        eprintln!("java-debug: 操作 {f:#04x}・乗っている {:?}・前のしゃがみ {was}", s.body.riding.map(|r| r.0));
    }
    s.body.sneaking = f & 0x20 != 0;
    // スクリプトの playerButtonInput は input.rs の keys が SneakDown の変わり目で出す
    let fwd = (f & 1 != 0) as i32 - (f & 2 != 0) as i32;
    let side = (f & 4 != 0) as i32 - (f & 8 != 0) as i32;
    s.move_vec = [side as f32, fwd as f32];
    if s.body.riding.is_some() && s.body.sneaking && !was {
        s.events.push(Event::Dismount);
    }
}

/// MOVE_VEHICLE（26.3: PositionAndRotation = 位置 f64×3・yaw f32・pitch f32、地面 bool）。
/// 位置・向きは Java の決め方のまま出来事にし、mod.rs の poll が ents::vehicle_from_java で統合版の決め方に戻す
pub(crate) fn move_vehicle(s: &mut Session, r: &mut R) -> io::Result<()> {
    let pos = [r.f64()? as f32, r.f64()? as f32, r.f64()? as f32];
    let yaw = r.f32()?;
    let _pitch = r.f32()?;
    if let Some((v, _, _)) = s.body.riding {
        if pos.iter().all(|x| x.is_finite()) {
            s.events.push(Event::VehicleMove(v, pos, yaw));
        }
    }
    Ok(())
}
