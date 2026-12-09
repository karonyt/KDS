//! ロードストーンコンパスと「位置の台帳」（PositionTrackingDB）。
//!
//! BDS 1.26.70.3 で撮った（12/9 夜。gt-join-2670 の「!track」）:
//! - コンパスをロードストーンに使うと、石ごとに番号（1 から順）が付き、コンパスは lodestone_compass（nbt trackingHandle: 番号）になる。
//!   同じ石にもう 1 本使うと同じ番号（＝同じ物なので重なる）。新しい番号のときだけ、台帳の中身がクライアントへ配られる
//!   （パケット 153・action 0・{dim, id: "0x00000002", pos: [x, y, z], status: 0, version: 1}）。
//!   音は lodestone_compass.link_compass_to_lodestone（ブロックの中心）。つないだコンパスを石に使っても音だけ。
//! - クライアントは、番号の付いたコンパスを見ると問い合わせる（パケット 154・action 0・番号）。知らない番号への返事は action 2・中身は空。
//! - 石が無くなると、action 1・status 2 が配られる。同じ所に置き直しても、その番号は戻らない（次につなぐと新しい番号）。
//!
//! 保存は <ワールド>/karo-lodestones.txt（1 行に「番号 次元 x y z 生死」）。石が無くなったかは 1 秒ごとに見る
//! （BDS はその場で配る。壊す道がいくつもあるので、ここでは見回りにした）。
//! 無くなった番号への問い合わせの返事（action 1・status 2）は推測（BDS では問い合わせていない）。
use super::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{self, Compound, Enc, Value};
use crate::proto::packets::packet;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

pub const ID_REQUEST: u32 = 154;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    dim: i32,
    pos: [i32; 3],
    alive: bool,
}

#[derive(Default)]
struct Db {
    loaded: bool,
    dirty: bool,
    list: BTreeMap<i32, Entry>,
}

static DB: Mutex<Db> = Mutex::new(Db { loaded: false, dirty: false, list: BTreeMap::new() });

fn file(shared: &Shared) -> Option<PathBuf> {
    shared.world()?;
    shared.players_dir.parent().map(|p| p.join("karo-lodestones.txt"))
}

fn parse(text: &str) -> BTreeMap<i32, Entry> {
    text.lines()
        .filter_map(|l| {
            let v: Vec<i32> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 6).then(|| (v[0], Entry { dim: v[1], pos: [v[2], v[3], v[4]], alive: v[5] != 0 }))
        })
        .collect()
}

fn dump(list: &BTreeMap<i32, Entry>) -> String {
    list.iter().map(|(id, e)| format!("{id} {} {} {} {} {}\n", e.dim, e.pos[0], e.pos[1], e.pos[2], e.alive as i32)).collect()
}

fn with<R>(shared: &Shared, f: impl FnOnce(&mut Db) -> R) -> R {
    let mut db = DB.lock().unwrap();
    if !db.loaded {
        db.loaded = true;
        db.list = file(shared).and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or_default();
    }
    f(&mut db)
}

fn payload(id: i32, e: &Entry) -> Compound {
    let mut c = Compound::new();
    c.insert("dim", Value::Int(e.dim));
    c.insert("id", Value::String(format!("0x{:08x}", id)));
    c.insert("pos", Value::List(3, e.pos.iter().map(|v| Value::Int(*v)).collect()));
    c.insert("status", Value::Byte(if e.alive { 0 } else { 2 }));
    c.insert("version", Value::Byte(1));
    c
}

fn broadcast_pk(action: u8, id: i32, body: Compound) -> Vec<u8> {
    packet(153, |w| {
        w.u8(action).vari32(id);
        nbt::write_root(w, Enc::Network, "", &Value::Compound(body));
    })
}

fn entry_pk(id: i32, e: &Entry) -> Vec<u8> {
    broadcast_pk(if e.alive { 0 } else { 1 }, id, payload(id, e))
}

/// クライアントの問い合わせへの返事
pub fn reply(shared: &Shared, id: i32) -> Vec<u8> {
    with(shared, |db| match db.list.get(&id) {
        Some(e) => entry_pk(id, e),
        None => broadcast_pk(2, id, Compound::new()),
    })
}

/// その石の番号（無ければ発行）。新しく発行したときは、配るパケットも返す
pub fn link(shared: &Shared, dim: i32, pos: [i32; 3]) -> (i32, Option<Vec<u8>>) {
    with(shared, |db| {
        if let Some((&id, _)) = db.list.iter().find(|(_, e)| e.alive && e.dim == dim && e.pos == pos) {
            return (id, None);
        }
        let id = db.list.keys().next_back().copied().unwrap_or(0) + 1;
        let e = Entry { dim, pos, alive: true };
        db.list.insert(id, e);
        db.dirty = true;
        (id, Some(entry_pk(id, &e)))
    })
}

/// 1 秒ごと: 石が無くなった番号を消して配る（読み込まれていない所は見ない）
pub fn tick(sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut super::players::Outbox, now: u64) {
    if now % 20 != 7 {
        return;
    }
    let gone: Vec<Vec<u8>> = with(shared, |db| {
        let mut v = vec![];
        for (&id, e) in db.list.iter_mut().filter(|(_, e)| e.alive) {
            let Some(w) = shared.world_in(e.dim) else { continue };
            let Some(r) = w.block_at(e.pos, &shared.blocks, shared.air, shared.fallback_block) else { continue };
            if super::blocks::state::short(&shared.blocks, r) != "lodestone" {
                e.alive = false;
                v.push(entry_pk(id, e));
            }
        }
        if !v.is_empty() {
            db.dirty = true;
        }
        v
    });
    for p in gone {
        for (&id, s) in sessions.iter() {
            if s.state == State::InGame {
                out.push(id, p.clone());
            }
        }
    }
}

/// ワールドの保存のときに書く
pub fn save(shared: &Shared) {
    let Some(path) = file(shared) else { return };
    let text = {
        let mut db = DB.lock().unwrap();
        if !db.dirty {
            return;
        }
        db.dirty = false;
        dump(&db.list)
    };
    if let Err(e) = crate::config::write_atomic(&path, text.as_bytes()) {
        eprintln!("ロードストーンの台帳を書けない: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trip() {
        let mut m = BTreeMap::new();
        m.insert(1, Entry { dim: 0, pos: [724, 120, 0], alive: true });
        m.insert(2, Entry { dim: 1, pos: [-5, 64, -900], alive: false });
        assert_eq!(parse(&dump(&m)), m);
        assert!(parse("こわれた行\n3 0 1 2\n").is_empty());
    }

    #[test]
    fn packet_shape() {
        // action・番号（zigzag の varint）・NBT。知らない番号は空の compound
        let p = broadcast_pk(2, 5, Compound::new());
        assert_eq!(&p[p.len() - 5..], &[2, 10, 0x0a, 0x00, 0x00]);
        let e = Entry { dim: 0, pos: [1200, 120, 0], alive: true };
        let c = payload(2, &e);
        assert_eq!(c.str("id"), Some("0x00000002"));
        assert_eq!(c.int("status"), Some(0));
    }
}
