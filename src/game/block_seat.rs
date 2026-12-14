//! ブロックに乗る（ScriptAPI Entity.startPassengerOfBlock / stopPassengerOfBlock / isPassengerOfBlock）。
//! SetPassengerOfBlock（357）を本人と同じ次元の人へ送る。12/13 運営「ブロックに座る API が上手く行っていない」
//! （前は JS の印だけで、何も送っていなかった）。
//!
//! BDS 1.26.70.3 の実測（12/9 模擬プレイヤー・メモリ block-seat-20261209）:
//! - どのブロック・空中でも受け付ける。座っている間 location（足）= ブロック位置 + offset − 1.62（目 = 位置 + offset）
//! - しゃがみでは降りない。テレポートで自動で降りる。降りると座っていた位置（床に埋まる）に残る
//! - rotation は絶対の yaw（度）
//! 12/13 bot で撮った（/srv/bulk/work/seatcap）: 本人にも同じ次元のほかの人にも SetPassengerOfBlock だけが届く
//! （MovePlayer・SetActorData・SetActorLink は無し）。emote は Standing 0・Riding 1・Laying 2。
//! 降りると Data が無い（false）357。/tp では MovePlayer のあとに降りた 357。
//! setblock で空気にしても降りず、357 も来なかった（isPassengerOfBlock も true のまま。12/9 の模擬プレイヤーの測りとは違う）。
//! BlockType は oak_stairs で 4351524609855976905（何の番号かは分からない。KDS はネットワークの rid を入れる）、
//! PackUUID は startPassengerOfBlock を呼んだ行動パックの header.uuid（試験のパックの uuid と同じだった）
use super::players::Outbox;
use super::session::{Session, State};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub dim: i32,
    pub pos: [i32; 3],
    pub offset: [f32; 3],
    pub rotation: f32,
    pub limit: f32,
    /// PassengerOfBlockEmoteType（BDS 1.26.70.3: Standing 0・Riding 1・Laying 2）
    pub emote: u8,
    /// 乗ったときのブロック（ワールドの rid）
    pub rid: Option<u32>,
    /// パケットに入れるブロックの番号（ネットワークの rid）
    pub net: u64,
    /// 呼んだ行動パックの uuid（16 バイト・文字の並びのまま）
    pub pack: [u8; 16],
    /// 見えない座席（半径 0 の雲）の番号。start が決める
    pub ent: u64,
}

/// "a593bc2d-720a-…" → 16 バイト（読めなければ 0）
pub fn uuid_bytes(s: &str) -> [u8; 16] {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut b = [0u8; 16];
    if h.len() == 32 {
        for (i, x) in b.iter_mut().enumerate() {
            *x = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap_or(0);
        }
    }
    b
}

impl Seat {
    /// 座っている間の目の位置
    pub fn eye(&self) -> [f32; 3] {
        [self.pos[0] as f32 + self.offset[0], self.pos[1] as f32 + self.offset[1], self.pos[2] as f32 + self.offset[2]]
    }
}

/// SetPassengerOfBlock（357）。seat が None なら降りた
pub fn packet(unique_id: i64, seat: Option<&Seat>) -> Vec<u8> {
    crate::proto::packets::packet(357, |w| {
        w.vari64(unique_id);
        match seat {
            None => {
                w.bool(false);
            }
            Some(s) => {
                w.bool(true);
                w.block_pos(s.pos).vec3(s.offset).f32(s.rotation).f32(s.limit).u8(s.emote).u64(s.net).uuid(s.pack);
            }
        }
    })
}

/// 本人と同じ次元の人へ（座った・降りた）
fn tell(sessions: &HashMap<ConnId, Session>, me: &Session, p: &[u8], out: &mut Vec<(ConnId, Vec<u8>)>) {
    for (&c, o) in sessions {
        if o.state == State::InGame && o.dim == me.dim {
            out.push((c, p.to_vec()));
        }
    }
}

/// 座席の番号（プレイヤーの番号から。モブの番号とぶつからない大きな値）
fn seat_ent(runtime_id: u64) -> u64 {
    (1u64 << 42) | runtime_id
}

/// 乗せる。送るパケット（宛先, 中身）を返す。
/// 12/14 運営「357（SetPassengerOfBlock）では実機で乗れない」→ 見えない座席（半径 0 の雲）を出して SetActorLink で乗せる（トロッコと同じ乗り）。
/// アドオンから見える状態（isPassengerOfBlock・降りたときの位置）は今までと同じ
pub fn start(sessions: &mut HashMap<ConnId, Session>, id: ConnId, mut seat: Seat) -> Vec<(ConnId, Vec<u8>)> {
    let mut out = vec![];
    let Some(s) = sessions.get_mut(&id) else { return out };
    // 前の座席が残っていたら先に降ろす
    let mut old = vec![];
    if let Some(prev) = s.block_seat.take() {
        s.body.riding = None;
        old.push((s.runtime_id, prev.ent));
    }
    seat.ent = seat_ent(s.runtime_id);
    s.position = seat.eye();
    s.yaw = seat.rotation;
    s.head_yaw = seat.rotation;
    s.reset_fall();
    // 席の位置の差 = 目の高さ（トロッコなどの席と同じ RIDER_EYE）。台は目の RIDER_EYE 下
    let off = [0.0, super::mobs::ride::RIDER_EYE, 0.0];
    let eye = seat.eye();
    let ent_pos = [eye[0], eye[1] - off[1], eye[2]];
    s.body.riding = Some((seat.ent, off, None));
    s.body.riding_rot = None;
    let uid = s.runtime_id as i64;
    let ps = vec![
        super::mobs::cloud::hidden_add_packet(seat.ent, ent_pos),
        crate::proto::packets::set_actor_link(seat.ent as i64, uid, 1, false, true),
    ];
    s.block_seat = Some(seat);
    s.block_seat_left = false;
    let s = &sessions[&id];
    for p in &ps {
        tell(sessions, s, p, &mut out);
    }
    out
}

/// 降ろす（位置はそのまま＝座っていた位置に残る）。見えない座席を消す
pub fn stop(sessions: &mut HashMap<ConnId, Session>, id: ConnId) -> Vec<(ConnId, Vec<u8>)> {
    let mut out = vec![];
    let Some(s) = sessions.get_mut(&id) else { return out };
    let seat = s.block_seat.take();
    if seat.is_none() && !s.block_seat_left {
        return out;
    }
    s.block_seat_left = false;
    let ent = seat.map(|x| x.ent).unwrap_or_else(|| seat_ent(s.runtime_id));
    if s.body.riding.is_some_and(|r| r.0 == ent) {
        s.body.riding = None;
        s.body.riding_rot = None;
    }
    let ps = [
        crate::proto::packets::set_actor_link(ent as i64, s.runtime_id as i64, 0, true, true),
        crate::proto::packets::remove_actor(ent as i64),
    ];
    let s = &sessions[&id];
    for p in &ps {
        tell(sessions, s, p, &mut out);
    }
    out
}

/// 毎 tick: テレポートで降りた人・次元が変わった人を降ろして知らせる（ブロックが変わっても降ろさない: BDS と同じ）
pub fn tick(sessions: &mut HashMap<ConnId, Session>, _shared: &super::session::Shared, out: &mut Outbox) {
    let mut drop = vec![];
    for (&c, s) in sessions.iter() {
        if s.block_seat_left {
            drop.push(c);
            continue;
        }
        let Some(st) = &s.block_seat else { continue };
        if s.dim != st.dim {
            drop.push(c);
        }
    }
    for c in drop {
        if let Some(s) = sessions.get_mut(&c) {
            s.block_seat = None;
            s.block_seat_left = true;
        }
        for (to, p) in stop(sessions, c) {
            out.push(to, p);
        }
    }
}

/// あとから見えるようになった人へ（AddPlayer のあと。乗るつながりは players.rs の riding_link_pk が送る）
pub fn for_viewer(s: &Session) -> Option<Vec<u8>> {
    let st = s.block_seat.as_ref()?;
    let eye = st.eye();
    Some(super::mobs::cloud::hidden_add_packet(st.ent, [eye[0], eye[1] - super::mobs::ride::RIDER_EYE, eye[2]]))
}
