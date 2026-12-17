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
//!
//! プレイリスト（26.70.20・26.70.23）: 真上に 1 つだけのチェスト・トラップチェスト・銅のチェスト（錆び・蝋付き含む。ラージ・樽・シュルカーは対象外）が
//! あると、曲が終わるたびに、鳴り終えたレコードをチェストの空きへ戻し、次のスロットのレコード（空きとレコード以外は飛ばす・最後の次は最初）を読み込む。
//! 鳴っているレコードを取り出すと、すぐ次へ進む。チェストにほかのレコードが無ければ、同じレコードをもう一度鳴らす。鳴らせるものが無ければ止まって、
//! 1 秒ごとに見直す（公式は 10 秒ごと・中身が変わったとき。1 秒ごとは、その両方を含む）。出し入れでスカルクの振動は出さない（KDS のジュークボックスは元から出さない）。
//! 再生位置はジュークボックスのブロックエンティティの PlaylistPosition（Int・今鳴っているレコードが元いたチェストのスロット。無ければ -1）。
//! **BDS 1.26.70.3 では確かめていない（実行ファイルに PlaylistPosition・minecraft:jukebox_playlist_source の文字列があるだけ）。**
//! 戻す場所（元のスロット）・満杯のとき（元の位置が埋まっていれば最初の空き・空きが無ければ戻さずその曲をもう一度）・再生位置の意味・
//! 再起動をまたいだ再開（しない）・空のジュークボックスが自分で始めること（右クリック・レコードを入れた後の見張り登録から。1 秒ごと）は推測。
use super::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

type P = [i32; 3];

/// 再生中のジュークボックス: (次元, 位置) → 終わる tick
static PLAYING: LazyLock<Mutex<HashMap<(i32, P), u64>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// プレイリストを見張っているジュークボックス（曲の合間・空のとき 1 秒ごとに見直す）
static WATCH: LazyLock<Mutex<HashSet<(i32, P)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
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

/// 鳴らしているレコードの名前（止めるときに、その曲の StopSound を送るため）
static DISCS: LazyLock<Mutex<HashMap<(i32, P), String>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 曲を止める: クライアントへ、その曲の StopSound（名前つき）と record.null を送る。
/// 原因（12/17 報告「抜いても曲が止まらず、別のレコードを入れると重なる」）: 前は record.null の LevelSoundEvent だけ送っていて、
/// 鳴っている record.<名前> を止める力が無かった（BDS は音の欄を送らずブロックエンティティの更新で止めるが、KDS は音で鳴らしているので音で止める）。
/// 実機のクライアントで止まるかは未確認（BDS の止め方も未確認）。
fn silence(sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P) {
    let disc = DISCS.lock().ok().and_then(|mut m| m.remove(&(crate::game::dim::current(), p)));
    if let Some(d) = disc {
        out.broadcast(sessions, &crate::proto::packets_cmd::stop_sound(&format!("record.{d}"), false), None);
    }
    out.broadcast(sessions, &sound("record.null", p, -1), None);
}

fn start(p: P, disc: &str) {
    if let Ok(mut m) = DISCS.lock() {
        m.insert((crate::game::dim::current(), p), disc.to_string());
    }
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
            silence(sessions, out, p);
            continue;
        }
        // 曲の終わり: プレイリストなら次へ（レコードはチェストへ戻る）
        if chest_above(&c, p).is_some() {
            watch(p, true);
            if playlist_step(&c, sessions, out, p, true) {
                continue;
            }
        }
        let be = jukebox_be(&c, p);
        c.w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
        // Java は曲の終わりに 1011（止める）を送る。統合版のクライアントには record.null（BDS では未確認）
        silence(sessions, out, p);
    }
    // プレイリストの見直し（止まっているもの。1 秒ごと）
    if now % 20 == 0 {
        let watching: Vec<(i32, P)> = WATCH.lock().map(|w| w.iter().copied().collect()).unwrap_or_default();
        for (d, p) in watching {
            let _dim = crate::game::dim::enter(d);
            let Some(c) = Ctx::new(shared) else { continue };
            if c.name(c.get(p)) != "jukebox" || chest_above(&c, p).is_none() {
                watch(p, false);
                continue;
            }
            if !playing(p) {
                playlist_step(&c, sessions, out, p, true);
            }
        }
    }
}

fn watch(p: P, on: bool) {
    if let Ok(mut w) = WATCH.lock() {
        let k = (crate::game::dim::current(), p);
        if on {
            w.insert(k);
        } else {
            w.remove(&k);
        }
    }
}

/// 真上の「1 つだけのチェスト」（チェスト・トラップチェスト・銅のチェスト。ラージ・樽・シュルカーは対象外）
fn chest_above(c: &Ctx, p: P) -> Option<P> {
    let q = [p[0], p[1] + 1, p[2]];
    let rid = c.get(q);
    let n = c.name(rid);
    if !(matches!(n, "chest" | "trapped_chest") || n.ends_with("copper_chest")) {
        return None;
    }
    let s = c.shared;
    let single = pair_partner(q, |r| c.name(c.get(r)) == n, |r| c.w.block_entity(r, &s.blocks, s.fallback_block)).is_none();
    single.then_some(q)
}

/// チェストの p 番の次（最後の次は最初）から、レコードのあるスロットを探す。p が -1 なら 0 番から。自分（p）は最後
fn next_disc_slot(items: &[Option<Stack>], pos: i64, is_disc: impl Fn(&Stack) -> bool) -> Option<usize> {
    let n = items.len() as i64;
    (1..=n).map(|i| (pos + i).rem_euclid(n) as usize).find(|&i| items[i].as_ref().is_some_and(|x| !x.is_empty() && is_disc(x)))
}

/// プレイリストを 1 つ進める。returning: ジュークボックスに入っているレコード（鳴り終えた）をチェストへ戻してから次を読む。
/// false（取り出された後）なら、入っている物には触らず次を読むだけ。鳴らし始めたら true。
fn playlist_step(c: &Ctx, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, returning: bool) -> bool {
    let s = c.shared;
    let Some(q) = chest_above(c, p) else { return false };
    let mut be = jukebox_be(c, p);
    let mut cbe = c.w.block_entity(q, &s.blocks, s.fallback_block).unwrap_or_else(|| {
        let mut b = Compound::new();
        b.insert("id", Value::String("Chest".into()));
        b.insert("Items", Value::List(10, vec![]));
        b
    });
    let mut items = entity::items_from_nbt(&cbe, 27, &s.tables);
    let pos = be.int("PlaylistPosition").unwrap_or(-1);
    let cur = record_of(&be, s);
    let mut kept = cur.clone();
    if returning {
        if let Some(r) = &cur {
            // 元のスロット → 最初の空き。無ければ戻せない（その曲をもう一度）
            let slot = (pos >= 0 && (pos as usize) < 27 && items[pos as usize].is_none()).then_some(pos as usize).or_else(|| items.iter().position(|x| x.is_none()));
            if let Some(i) = slot {
                items[i] = Some(r.clone());
                be.0.retain(|(k, _)| k != "RecordItem");
                kept = None;
            }
        }
    }
    let next = if kept.is_some() { None } else { next_disc_slot(&items, pos, |x| disc_of(s.tables.name(x.id)).is_some()) };
    let mut started: Option<String> = None;
    if let Some(i) = next {
        let rec = items[i].take().unwrap();
        started = disc_of(s.tables.name(rec.id)).map(str::to_string);
        let mut one = rec;
        one.count = 1;
        one.stack_id = 0;
        let mut nbt = inv::stack_to_nbt(&one, 0, &s.tables, &s.blocks);
        nbt.0.retain(|(k, _)| k != "Slot");
        be.insert("RecordItem", Value::Compound(nbt));
        be.insert("PlaylistPosition", Value::Int(i as i32));
    } else if let Some(r) = &kept {
        // 戻せなかった: 同じ曲をもう一度
        started = disc_of(s.tables.name(r.id)).map(str::to_string);
    }
    let chest_changed = returning && cur.is_some() && kept.is_none() || next.is_some();
    if chest_changed {
        cbe.insert("Items", entity::items_to_nbt(&items, &s.tables, &s.blocks));
        c.w.set_block_entity(q, Some(cbe.clone()), &s.blocks, s.fallback_block);
        out.broadcast(sessions, &block_actor_data(q, &with_pos(&cbe, q)), None);
    }
    write(c, sessions, out, p, be);
    silence(sessions, out, p);
    match started {
        Some(d) => {
            start(p, &d);
            out.broadcast(sessions, &sound(&format!("record.{d}"), p, -1), None);
            true
        }
        None => false,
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
    if chest_above(acc.c, p).is_some() {
        watch(p, true);
    }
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
    let playlist = chest_above(c, p).is_some();
    if playlist {
        watch(p, true);
    }
    if let Some(rec) = record_of(&be, shared) {
        if !crate::game::players::may_edit(&sessions[&id], shared, p) {
            return true;
        }
        be.0.retain(|(k, _)| k != "RecordItem");
        stop(p);
        write(c, sessions, out, p, be);
        ents.spawn_item(shared, sessions, out, rec, [p[0] as f32 + 0.5, p[1] as f32 + 1.2, p[2] as f32 + 0.5], [0.0, 0.2, 0.0], 10);
        silence(sessions, out, p);
        if playlist {
            // 鳴っているレコードを取り出すと、すぐ次へ（取り出したものはチェストへ戻らない）
            playlist_step(c, sessions, out, p, false);
        }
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
    silence(sessions, out, p);
    start(p, &disc);
    be.insert("PlaylistPosition", Value::Int(-1));
    write(c, sessions, out, p, be);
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
        silence(sessions, out, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(n: u32) -> Stack {
        Stack { id: n as i16, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }
    }

    #[test]
    fn next_slot_skips_empty_and_non_disc_and_wraps() {
        let mut v: Vec<Option<Stack>> = vec![None; 27];
        v[2] = Some(st(1));
        v[5] = Some(st(2)); // レコードでない
        v[9] = Some(st(1));
        let disc = |x: &Stack| x.id == 1;
        assert_eq!(next_disc_slot(&v, -1, disc), Some(2));
        assert_eq!(next_disc_slot(&v, 2, disc), Some(9));
        assert_eq!(next_disc_slot(&v, 9, disc), Some(2)); // 最後の次は最初
        assert_eq!(next_disc_slot(&v, 26, disc), Some(2));
        v[9] = None;
        assert_eq!(next_disc_slot(&v, 2, disc), Some(2)); // ほかが無ければ同じもの
        v[2] = None;
        assert_eq!(next_disc_slot(&v, -1, disc), None);
    }
}
