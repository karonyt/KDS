//! ジュークボックス: レコードを入れると鳴り（LevelSoundEvent record.<名前>）、もう一度使うとレコードが上に飛び出して止まる。
//! 壊すとレコードも落ちる。ブロックエンティティは BDS と同じ形（id Jukebox・RecordItem）。比較器の強さは redstone/engine.rs の disc_signal。
//!
//! BDS では撮れていない（gt-join の右クリックが BDS に通らない）。入れる・出す・音は dragonfly の jukebox.go
//! （入れる前と出すときに record.null、入れたら record.<名前>）、「再生中」の表示は Text の jukebox_popup（record.nowPlaying）。
//!
//! ホッパー（hopper.rs の run から）: 向いている先が空のジュークボックスならレコードを 1 枚入れて鳴らす。
//! ジュークボックスの下のホッパーは、曲が終わったレコードだけ取る（再生中は取れない）。
//! 「再生中」は記録に書かず、この表（PLAYING）に終わる tick を持つ（サーバーを止めると、入っているレコードは終わった扱い）。
//! 曲の長さと「再生中だけまわりへ信号 15・比較器はレコードがある間ずっと曲の番号」は Java 26.4 の実装から
//! （JukeboxSongPlayer・JukeboxBlock.ownSignal・data/minecraft/jukebox_song）。
//!
//! BDS 1.26.70.3 で測った（12/9。ドロッパーから曲 11 = 71 秒を入れ、下にホッパー・横にレッドストーンの線）:
//! - 入った時: UpdateBlock（同じ番号）と BlockActorData {BlockEntityVersion 0・FinishedRecording 0・RecordItem・TicksPlaying 1}。
//! - 再生中は隣の線が 15。72.05 秒後（71 秒 + 20 tick）に UpdateBlock と BlockActorData {FinishedRecording 1・TicksPlaying 0・RecordItem なし}
//!   （終わった時点で下のホッパーが取った）、線は 0。→ 曲の長さ・再生中だけ 15・終わったら取れる、は BDS と同じ。
//! - **BDS は LevelSoundEvent（record.<名前>・record.null）を送らなかった**。クライアントはブロックエンティティの TicksPlaying・
//!   FinishedRecording を見て鳴らしているらしい。KDS は今も LevelSoundEvent で鳴らし、この 2 つの欄は書いていない
//!   （両方送ると二重に鳴るかもしれないので、実機で確かめてから BDS の形にする）。右クリックで入れたときの BDS の形は未確認。
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

type P = [i32; 3];

/// 再生中のジュークボックス: (次元, 位置) → 終わる tick
static PLAYING: LazyLock<Mutex<HashMap<(i32, P), u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// 今の tick（tick が毎回書く。右クリックの側は tick を知らないので）
static NOW: AtomicU64 = AtomicU64::new(0);

/// 曲の長さ（秒）。Java 26.4 の data/minecraft/jukebox_song/<名前>.json の length_in_seconds
pub fn song_seconds(disc: &str) -> u32 {
    match disc {
        "13" => 178,
        "cat" => 185,
        "blocks" => 345,
        "chirp" => 185,
        "far" => 174,
        "mall" => 197,
        "mellohi" => 96,
        "stal" => 150,
        "strad" => 188,
        "ward" => 251,
        "11" => 71,
        "wait" => 238,
        "otherside" => 195,
        "5" => 178,
        "pigstep" => 149,
        "relic" => 218,
        "creator" => 176,
        "creator_music_box" => 73,
        "precipice" => 299,
        "tears" => 175,
        "lava_chicken" => 134,
        "bounce" => 234,
        "flurry" => 154,
        _ => 180,
    }
}

/// 鳴り終わるまでの tick（Java の JukeboxSong.hasFinished: 長さ × 20 + 20）。KARO_JUKEBOX_TICKS は試験用の上書き
fn song_ticks(disc: &str) -> u64 {
    static OVERRIDE: LazyLock<Option<u64>> = LazyLock::new(|| std::env::var("KARO_JUKEBOX_TICKS").ok().and_then(|v| v.parse().ok()));
    OVERRIDE.unwrap_or(song_seconds(disc) as u64 * 20 + 20)
}

fn start(p: P, disc: &str) {
    let end = NOW.load(Ordering::Relaxed) + song_ticks(disc);
    if let Ok(mut m) = PLAYING.lock() {
        m.insert((crate::game::dim::current(), p), end);
    }
}

fn stop(p: P) -> bool {
    PLAYING.lock().map(|mut m| m.remove(&(crate::game::dim::current(), p)).is_some()).unwrap_or(false)
}

/// 再生中か（今の次元）。レッドストーン（redstone/engine.rs）とホッパーが見る
pub fn playing(p: P) -> bool {
    PLAYING.lock().map(|m| !m.is_empty() && m.contains_key(&(crate::game::dim::current(), p))).unwrap_or(false)
}

/// 単体テスト用: 再生中の印を付ける・下ろす
#[cfg(test)]
pub fn test_set(p: P, on: bool) {
    if on {
        start(p, "13");
    } else {
        stop(p);
    }
}

/// レコードか
pub fn is_disc(name: &str) -> bool {
    disc_of(name).is_some()
}

/// 毎 tick（main から）: 曲が終わったジュークボックスの「再生中」を下ろす。
/// 記録を書き直して、まわりのレッドストーン（信号 15 が消える）と下のホッパー（取れるようになる）へ知らせる。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, now: u64) {
    NOW.store(now, Ordering::Relaxed);
    let list: Vec<((i32, P), u64)> = {
        let Ok(m) = PLAYING.lock() else { return };
        if m.is_empty() {
            return;
        }
        // 終わったものと、1 秒ごとに全部（ブロックが /setblock などで無くなっていないか）
        m.iter().filter(|(_, end)| **end <= now || now % 20 == 0).map(|(k, e)| (*k, *e)).collect()
    };
    for ((d, p), end) in list {
        let _dim = crate::game::dim::enter(d);
        let Some(c) = Ctx::new(shared) else { continue };
        let gone = c.name(c.get(p)) != "jukebox";
        if !gone && end > now {
            continue;
        }
        stop(p);
        if gone {
            continue;
        }
        let be = jukebox_be(&c, p);
        c.w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
        // Java は曲の終わりに 1011（止める）を送る。統合版のクライアントには record.null（BDS では未確認）
        out.broadcast(sessions, &sound("record.null", p, -1), None);
    }
}

/// ホッパーからレコードを 1 枚入れる（空のときだけ）。入れたら鳴らす（Java の JukeboxBlockEntity.canPlaceItem・setTheItem）
pub(super) fn hopper_put(acc: &mut hopper::Acc, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, st: &Stack) -> bool {
    let s = acc.c.shared;
    let Some(disc) = disc_of(s.tables.name(st.id)).map(str::to_string) else { return false };
    let mut be = acc.be(p).filter(|b| b.str("id") == Some("Jukebox")).cloned().unwrap_or_else(|| {
        let mut b = Compound::new();
        b.insert("id", Value::String("Jukebox".into()));
        b
    });
    if record_of(&be, s).is_some() {
        return false;
    }
    let mut one = st.clone();
    one.count = 1;
    one.stack_id = 0;
    let mut nbt = inv::stack_to_nbt(&one, 0, &s.tables, &s.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    be.insert("RecordItem", Value::Compound(nbt));
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    acc.put_be(p, be);
    out.broadcast(sessions, &sound(&format!("record.{disc}"), p, -1), None);
    start(p, &disc);
    true
}

/// 入っているレコード（ホッパーが karo の hopperItemMove の before を呼ぶ前に見る）。取れるのは曲が終わったときだけなので、take なら再生中は None
pub(super) fn hopper_record(acc: &mut hopper::Acc, p: P, take: bool) -> Option<Stack> {
    if take && playing(p) {
        return None;
    }
    let s = acc.c.shared;
    acc.be(p).filter(|b| b.str("id") == Some("Jukebox")).and_then(|b| record_of(b, s))
}

/// 下のホッパーがレコードを取る。再生中は取れない（曲が終わったレコードだけ）
pub(super) fn hopper_take(acc: &mut hopper::Acc, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P) -> Option<Stack> {
    if playing(p) {
        return None;
    }
    let s = acc.c.shared;
    let mut be = acc.be(p).filter(|b| b.str("id") == Some("Jukebox")).cloned()?;
    let rec = record_of(&be, s)?;
    be.0.retain(|(k, _)| k != "RecordItem");
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    acc.put_be(p, be);
    Some(rec)
}

/// レコードか（minecraft:music_disc_13 → "13"）
fn disc_of(name: &str) -> Option<&str> {
    name.strip_prefix("minecraft:music_disc_")
}

fn jukebox_be(c: &Ctx, p: [i32; 3]) -> Compound {
    let s = c.shared;
    let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
    if be.str("id") != Some("Jukebox") {
        be = Compound::new();
        be.insert("id", Value::String("Jukebox".into()));
    }
    be
}

fn record_of(be: &Compound, shared: &Shared) -> Option<Stack> {
    be.compound("RecordItem").and_then(|i| inv::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty())
}

fn write(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: [i32; 3], be: Compound) {
    let s = c.shared;
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
}

/// 「再生中: 〜」（Text の jukebox_popup = 4。中身は翻訳キーと引数）
fn now_playing(disc: &str) -> Vec<u8> {
    crate::proto::packets::packet(crate::proto::packets::id::TEXT, |w| {
        w.bool(true).u8(2).u8(4).string("record.nowPlaying");
        w.varu32(1).string(&format!("%item.record_{disc}.desc"));
        w.string("").string("").bool(false);
    })
}

/// 右クリック。レコードが入っていれば出して止め、無ければ持っているレコードを入れて鳴らす。
/// ジュークボックスでない・空でレコードを持っていないなら false（ふつうに置く）
#[allow(clippy::too_many_arguments)]
pub(super) fn use_on(c: &Ctx, sessions: &mut HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, slot: Option<u8>, out: &mut Outbox, ents: &mut Entities) -> bool {
    let shared = c.shared;
    if debug() {
        eprintln!("ジュークボックス?: {:?} {} 手 {:?}", p, c.name(rid), held.map(|h| shared.tables.name(h.id).to_string()));
    }
    if c.name(rid) != "jukebox" {
        return false;
    }
    let mut be = jukebox_be(c, p);
    if let Some(rec) = record_of(&be, shared) {
        if !crate::game::players::may_edit(&sessions[&id], shared, p) {
            return true;
        }
        be.0.retain(|(k, _)| k != "RecordItem");
        stop(p);
        write(c, sessions, out, p, be);
        ents.spawn_item(shared, sessions, out, rec, [p[0] as f32 + 0.5, p[1] as f32 + 1.2, p[2] as f32 + 0.5], [0.0, 0.2, 0.0], 10);
        out.broadcast(sessions, &sound("record.null", p, -1), None);
        return true;
    }
    let Some(h) = held.filter(|h| !h.is_empty() && disc_of(shared.tables.name(h.id)).is_some()) else { return false };
    if !crate::game::players::may_edit(&sessions[&id], shared, p) {
        return true;
    }
    let disc = disc_of(shared.tables.name(h.id)).unwrap_or("13").to_string();
    let mut one = h.clone();
    one.count = 1;
    let mut nbt = inv::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
    nbt.0.retain(|(k, _)| k != "Slot");
    be.insert("RecordItem", Value::Compound(nbt));
    start(p, &disc);
    write(c, sessions, out, p, be);
    out.broadcast(sessions, &sound("record.null", p, -1), None);
    out.broadcast(sessions, &sound(&format!("record.{disc}"), p, -1), None);
    out.push(id, now_playing(&disc));
    if let Some(slot) = slot {
        let me = sessions.get_mut(&id).unwrap();
        if me.game_mode != 1 {
            let next = me.inv.main[slot as usize].clone().and_then(|mut x| {
                x.count = x.count.saturating_sub(1);
                (x.count > 0).then_some(x)
            });
            me.inv.set(Inv::Main, slot as usize, next);
        }
        let sl = me.inv.main[slot as usize].clone();
        out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
        let eq = inv::mob_equipment(me.runtime_id, &me.inv.held().cloned(), me.inv.held_slot, 0, &shared.tables);
        out.broadcast(sessions, &eq, Some(id));
    }
    true
}

/// 壊れた: レコードを落として止める
pub(super) fn broken(s: &Shared, sessions: &mut HashMap<ConnId, Session>, be: &Compound, p: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng) {
    stop(p);
    if let Some(rec) = record_of(be, s) {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(s, sessions, out, rec, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], v, 10);
        out.broadcast(sessions, &sound("record.null", p, -1), None);
    }
}
