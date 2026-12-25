//! 予約 tick の保存: チャンクの PendingTicks 記録（LevelDB のチャンクのキー 0x33）。BDS と同じ形:
//! { currentTick: Int, tickList: [ { blockState: {name, states, version}, time: Long, x: Int, y: Int, z: Int } ] }
//! time は currentTick と同じ数え方の、動く時刻。ここでは「今」を currentTick に書き、time = 今 + 残り tick にする。
//! KWF は知らない記録をバイト列のまま持つので、そのまま LevelDB へ戻せる。
//! 扱わないブロック（アドオンの物・棚など）の予約は読んだまま持ち、書くときに一緒に戻す。

use super::kind::{Kinds, K};
use crate::game::session::Shared;
use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Compound, Enc, Value};

pub const TAG_PENDING_TICKS: u8 = 0x33;

/// 扱わない予約（位置, 残り tick, blockState）
#[derive(Clone, Debug)]
pub struct Foreign {
    pub pos: [i32; 3],
    pub delay: i64,
    pub state: Compound,
}

/// 落ちるブロックか（Queue::falls で待つ物）
pub fn falls(k: &Kinds, rid: u32) -> bool {
    matches!(k.get(rid).k, K::Falling | K::Powder(_) | K::Snow)
}

/// 予約を動かすブロックか（液体・火・ドリップリーフの傾き・落ちるブロック）
pub fn handled(k: &Kinds, rid: u32) -> bool {
    falls(k, rid) || matches!(k.get(rid).k, K::Liquid { .. } | K::Fire | K::SoulFire | K::Dripleaf | K::Ghast | K::Bubble | K::Coral(_))
}

/// 読む: (扱うもの (位置, ブロック, 残り tick), 扱わないもの)
pub fn decode(raw: &[u8], shared: &Shared) -> (Vec<([i32; 3], u32, u64)>, Vec<Foreign>) {
    let mut mine = vec![];
    let mut foreign = vec![];
    let k = super::kind::kinds(shared);
    let mut r = Reader::new(raw);
    while r.remaining() > 0 {
        let Ok((_, Value::Compound(c))) = nbt::read_root(&mut r, Enc::LittleEndian) else { break };
        let cur = c.int("currentTick").unwrap_or(0);
        let Some(Value::List(_, list)) = c.get("tickList") else { continue };
        for e in list {
            let Value::Compound(e) = e else { continue };
            let (Some(x), Some(y), Some(z)) = (e.int("x"), e.int("y"), e.int("z")) else { continue };
            let pos = [x as i32, y as i32, z as i32];
            let delay = e.int("time").unwrap_or(cur) - cur;
            let Some(bs) = e.compound("blockState") else { continue };
            let name = bs.str("name").unwrap_or("");
            let states = bs.compound("states").cloned().unwrap_or_default();
            match shared.blocks.find(name, &states).map(|s| s.network_hash) {
                Some(rid) if handled(k, rid) => mine.push((pos, rid, delay.max(1) as u64)),
                _ => foreign.push(Foreign { pos, delay, state: bs.clone() }),
            }
        }
    }
    (mine, foreign)
}

/// 書く（予約が 1 つも無ければ None = 記録を消す）。mine の時刻は now と同じ数え方。
pub fn encode(mine: &[([i32; 3], u32, u64)], foreign: &[Foreign], now: u64, shared: &Shared) -> Option<Vec<u8>> {
    if mine.is_empty() && foreign.is_empty() {
        return None;
    }
    let cur = now as i64;
    let mut list = vec![];
    for &(p, rid, t) in mine {
        let Some(b) = shared.blocks.by_hash(rid) else { continue };
        let bs = Compound::new()
            .with("name", Value::String(b.name.clone()))
            .with("states", Value::Compound(b.states.clone()))
            .with("version", Value::Int(b.version));
        list.push(Value::Compound(entry(bs, cur + (t as i64 - cur).max(1), p)));
    }
    for f in foreign {
        list.push(Value::Compound(entry(f.state.clone(), cur + f.delay, f.pos)));
    }
    let root = Compound::new().with("currentTick", Value::Int(cur as i32)).with("tickList", Value::List(10, list));
    let mut w = Writer::new();
    nbt::write_root(&mut w, Enc::LittleEndian, "", &Value::Compound(root));
    Some(w.into_inner())
}

fn entry(bs: Compound, time: i64, p: [i32; 3]) -> Compound {
    Compound::new()
        .with("blockState", Value::Compound(bs))
        .with("time", Value::Long(time))
        .with("x", Value::Int(p[0]))
        .with("y", Value::Int(p[1]))
        .with("z", Value::Int(p[2]))
}
