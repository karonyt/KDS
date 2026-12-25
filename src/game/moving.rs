//! ロード画面なしのサーバー移動（入口 karo-gate が本体を 2 つ以上持つとき）。
//!
//! 入口はプレイヤーとの接続を持ったまま、その人を別の本体（別のワールド）へ渡す。クライアントから見ると
//! 接続は切れず、StartGame もやり直さない（Transfer パケットを使わない）。更新のときの引き継ぎ（gate::Stash）と同じ仕組み。
//!
//! 流れ（元の本体）: request → 条件を確かめる（check）→ 画面を暗くする → 少し待つ → depart（前のワールドの物を
//! クライアントから消す・保存・引き継ぎを作る）→ 入口へ Move。行き先の本体は Session::resume（moved）で続きから。
//!
//! 条件:
//! - アイテム・ブロックの一覧（Shared::catalog）が同じ本体どうし。これは StartGame でしか送れない（RP も同じ）。
//! - プレイヤーの番号が PLAYER_BASE 以上（入口を通して入った人）。クライアントは自分の番号を StartGame で覚えていて
//!   変えられないので、行き先のワールドのエンティティの番号とぶつからない範囲から割り当てる（入口の接続番号は
//!   入口が動いている間ひとつずつ違う）。
//! - 次元が違う所へ出るときは ChangeDimension が要る（そのときだけ短い読み込み画面が出る）。
//!
//! クライアントに残っている前のワールドの物は、送ったパケットを見て覚えておき（track）、移る前に消す:
//! エンティティ（AddPlayer 12・AddActor 13・AddItemActor 15・AddPainting 22 ↔ RemoveActor 14）・ボスバー（BossEvent 74）。
//! プレイヤー一覧・スコアボードの表示・自分の効果・タイトル・音・霧・HUD・入力ロック・カメラは depart が戻す。
//! チャンクは、移る前に遠くを中心にした範囲を送って（depart）クライアントに捨てさせ、行き先が送り直す。

use super::players::Outbox;
use super::session::{Session, Shared, State};
use crate::gate::CoreInfo;
use crate::nethernet::server::ConnId;
use crate::proto::{packets as pk, packets_cmd as pc};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// 入口を通して入った人の番号はここから（+ 入口の接続番号）
pub const PLAYER_BASE: u64 = 1 << 40;

static ON: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Seen {
    actors: HashSet<i64>,
    bosses: HashSet<i64>,
}

#[derive(Default)]
struct Tracker {
    by_conn: HashMap<ConnId, Seen>,
    rid_conn: HashMap<u64, ConnId>,
}

static T: Mutex<Option<Tracker>> = Mutex::new(None);
static CORES: Mutex<Vec<CoreInfo>> = Mutex::new(Vec::new());
static REQ: Mutex<Vec<(ConnId, String)>> = Mutex::new(Vec::new());

/// 入口を通しているときだけ覚える（直接つなぐ本体・Windows 版では何もしない）
pub fn enable() {
    *T.lock().unwrap() = Some(Tracker::default());
    ON.store(true, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ON.load(Ordering::Relaxed)
}

pub fn bind(conn: ConnId, rid: u64) {
    if let Some(t) = T.lock().unwrap().as_mut() {
        t.rid_conn.insert(rid, conn);
        t.by_conn.insert(conn, Seen::default());
    }
}

pub fn unbind(conn: ConnId) {
    if let Some(t) = T.lock().unwrap().as_mut() {
        t.by_conn.remove(&conn);
        t.rid_conn.retain(|_, c| *c != conn);
    }
}

fn varu(p: &[u8], o: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let b = *p.get(*o)?;
        *o += 1;
        v |= ((b & 0x7f) as u64) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn vari(p: &[u8], o: &mut usize) -> Option<i64> {
    let v = varu(p, o)?;
    Some(((v >> 1) as i64) ^ -((v & 1) as i64))
}

/// 出す・消すパケットなら (番号, 出す=true/消す=false, ボスバーか)
fn parse(p: &[u8]) -> Option<(i64, bool, bool)> {
    // 速い道: 見出しが 1 バイトで 12〜15・22・74 のときだけ読む
    let h = *p.first()?;
    if !matches!(h, 12..=15 | 22 | 74) {
        return None;
    }
    let mut o = 1;
    match h {
        13 | 15 | 22 => Some((vari(p, &mut o)?, true, false)),
        14 => Some((vari(p, &mut o)?, false, false)),
        12 => {
            o += 16;
            let n = varu(p, &mut o)? as usize;
            o += n;
            Some((varu(p, &mut o)? as i64, true, false))
        }
        74 => {
            let id = vari(p, &mut o)?;
            match *p.get(o)? {
                0 => Some((id, true, true)),
                2 => Some((id, false, true)),
                _ => None,
            }
        }
        _ => None,
    }
}

enum To {
    Conn(ConnId),
    Rid(u64),
}

fn track(to: To, p: &[u8]) {
    let Some((id, add, boss)) = parse(p) else { return };
    let mut g = T.lock().unwrap();
    let Some(t) = g.as_mut() else { return };
    let conn = match to {
        To::Conn(c) => c,
        To::Rid(r) => match t.rid_conn.get(&r) {
            Some(c) => *c,
            None => return,
        },
    };
    let Some(s) = t.by_conn.get_mut(&conn) else { return };
    let set = if boss { &mut s.bosses } else { &mut s.actors };
    if add {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

/// Outbox::push から（接続あて）
#[inline]
pub fn sent_conn(conn: ConnId, p: &[u8]) {
    if ON.load(Ordering::Relaxed) {
        track(To::Conn(conn), p);
    }
}

/// Session::queue から（本人あて）
#[inline]
pub fn sent_rid(rid: u64, p: &[u8]) {
    if ON.load(Ordering::Relaxed) {
        track(To::Rid(rid), p);
    }
}

pub fn set_cores(v: Vec<CoreInfo>) {
    let mut g = CORES.lock().unwrap();
    if *g != v && v.len() >= 2 {
        // 変わったときだけ書く（移れる相手か＝アイテム・ブロックの一覧が同じかが、ログで分かるように）
        let mine = v.iter().find(|c| c.me).map(|c| c.catalog);
        let list: Vec<String> = v
            .iter()
            .map(|c| match (c.me, c.up, Some(c.catalog) == mine) {
                (true, _, _) => format!("{}（ここ）", c.name),
                (_, false, _) => format!("{}（停止中）", c.name),
                (_, _, true) => format!("{}（移れる）", c.name),
                _ => format!("{}（アイテム・ブロックの一覧が違うので移れない）", c.name),
            })
            .collect();
        eprintln!("入口の本体: {}", list.join("・"));
    }
    *g = v;
}

/// 入口が持つ本体の一覧（入口を通していなければ空）
pub fn cores() -> Vec<CoreInfo> {
    CORES.lock().unwrap().clone()
}

/// 入口が本体を 2 つ以上持っているか（このときだけ、入った人の番号を PLAYER_BASE から割り当てる）
pub fn multi() -> bool {
    enabled() && CORES.lock().unwrap().len() >= 2
}

/// 移動を頼む（コマンド・スクリプトから。次の回に main が check して進める）
pub fn request(conn: ConnId, target: &str) {
    REQ.lock().unwrap().push((conn, target.to_string()));
}

pub fn take_requests() -> Vec<(ConnId, String)> {
    std::mem::take(&mut *REQ.lock().unwrap())
}

/// 移れるか。移れなければ理由（日本語, 英語）
pub fn check(s: &Session, shared: &Shared, target: &str) -> Result<(), (&'static str, &'static str)> {
    if !enabled() {
        return Err(("このサーバーは入口（karo-gate）を通していないので、ロードなしの移動は使えません", "This server is not behind karo-gate"));
    }
    let list = cores();
    let Some(c) = list.iter().find(|c| c.name == target) else {
        return Err(("その名前のサーバーはありません", "No such server"));
    };
    if c.me {
        return Err(("もうそのサーバーにいます", "You are already on that server"));
    }
    if !c.up {
        return Err(("そのサーバーは今動いていません", "That server is not running now"));
    }
    if c.catalog != shared.catalog {
        return Err(("そのサーバーとはアイテム・ブロックの一覧が違うので、ロードなしでは移れません", "That server has different items/blocks"));
    }
    if s.state != State::InGame || s.dead || s.dim_changing.is_some() {
        return Err(("今は移れません", "You cannot move now"));
    }
    if s.runtime_id < PLAYER_BASE {
        return Err(("一度入り直すと移れるようになります", "Rejoin once to use this"));
    }
    Ok(())
}

/// Transfer の行き先が入口の本体か。そうなら (本体の名前, 名前で指したか)。
/// - 行き先のホスト名が本体の名前そのもの（/transfer @s earth）
/// - server.properties の gate-transfer-map（または KARO_GATE_TRANSFER_MAP）="ホスト:ポート=名前,ホスト=名前"
///   に当たる本当のアドレス（スクリプトが今までどおりのアドレスで transferPlayer しても、移れるならロードなしになる）
pub fn route(shared: &Shared, host: &str, port: u16) -> Option<(String, bool)> {
    if !enabled() {
        return None;
    }
    if let Some(c) = cores().iter().find(|c| c.name.eq_ignore_ascii_case(host)) {
        return Some((c.name.clone(), true));
    }
    // server.properties の gate-transfer-map は、起動のときに環境変数へ入る（config.rs の ENV_KEYS）
    let _ = shared;
    // 作業フォルダの gate-transfer-map（1 行に ホスト:ポート=名前,… を何行でも）があれば、それも見る。毎回読むので、書き換えれば再起動なしで効く
    // （環境変数の KARO_GATE_TRANSFER_MAP は起動のときに決まる。12/16 アドオンの Earth の宛先 19133 を入れ忘れて、Earth への移動がロードありになった）
    let file = std::fs::read_to_string("gate-transfer-map").unwrap_or_default().replace('\n', ",");
    let env = std::env::var("KARO_GATE_TRANSFER_MAP").unwrap_or_default();
    route_in(&format!("{env},{file}"), host, port).map(|n| (n, false))
}

fn route_in(map: &str, host: &str, port: u16) -> Option<String> {
    map.split(',').find_map(|e| {
        let (addr, name) = e.trim().rsplit_once('=')?;
        let hit = match addr.rsplit_once(':') {
            Some((h, p)) => h.eq_ignore_ascii_case(host) && p.parse() == Ok(port),
            None => addr.eq_ignore_ascii_case(host),
        };
        hit.then(|| name.trim().to_string())
    })
}

/// /transfer・transferPlayer から: 行き先が入口の本体なら、Transfer パケットの代わりにロードなしの移動を頼む。
/// None = 入口の本体ではない（呼ぶ側が Transfer を送る）。Some(None) = 頼んだ。
/// Some(Some(パケット)) = 名前で指したが移れない（理由を本人に送る。Transfer は送らない）
pub fn try_transfer(s: &Session, shared: &Shared, conn: ConnId, host: &str, port: u16) -> Option<Option<Vec<u8>>> {
    // Java 版の人: 入口は Java の中身を持たないので、ロードなしの移動はできない。本当のアドレスなら Java の Transfer で送る
    // Java の中継（src/java/proxy.rs）が扱えるなら、名前での移動もそちらへ（行き先の解決は java/mod.rs の poll）
    if crate::java::is_java(conn) {
        if (port == 0 || matches!(route(shared, host, port), Some((_, true)))) && !crate::java::can_proxy(conn) {
            return Some(Some(pk::text_raw(super::session::lang_text(
                &s.client.language_code,
                "Java 版では、このサーバー移動は使えません",
                "Java Edition players can't use this server move",
            ))));
        }
        crate::java::request_transfer(conn, host, port);
        return Some(None);
    }
    let (name, by_name) = route(shared, host, port)?;
    match check(s, shared, &name) {
        Ok(()) => {
            request(conn, &name);
            Some(None)
        }
        Err((ja, en)) if by_name => Some(Some(pk::text_raw(super::session::lang_text(&s.client.language_code, ja, en)))),
        // 本当のアドレスなら、ふつうの Transfer で行ける
        Err(_) => None,
    }
}

/// 「/server」を打てるか。server.properties の gate-server-command（または KARO_GATE_SERVER_COMMAND）: all（だれでも）・op（オペレーターから。既定）・off。
/// 入口が本体を 2 つ以上持っているときだけ
pub fn command_allowed(shared: &Shared, level: u8) -> bool {
    if !multi() {
        return false;
    }
    let _ = shared;
    match std::env::var("KARO_GATE_SERVER_COMMAND").ok().map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("all" | "true") => true,
        Some("off" | "false") => false,
        _ => level >= 1,
    }
}

/// 移る前の暗転（0.25 秒で暗く・0.8 秒そのまま・0.5 秒で戻る。その間に入れ替える）
pub fn fade_packet() -> Vec<u8> {
    super::cmd_more::camera_fade_pk([0.25, 0.8, 0.5])
}

/// 本体の入れ替え（SIGUSR1）の前に、その人へ出したボスバー（BossEvent 0 のまま消していない物）を消すパケット。
/// 新しい本体は出したボスバーを覚えていないので、残すとクライアントに前の本体のバーが残り、出し直した分と 2 本重なる（#1578）。
/// 覚えた物は忘れる（入れ替えのあと、新しい本体が bind し直す）
pub fn detach_boss_packets(conn: ConnId) -> Vec<Vec<u8>> {
    let seen = T.lock().unwrap().as_mut().and_then(|t| t.by_conn.get_mut(&conn).map(std::mem::take)).unwrap_or_default();
    seen.bosses
        .into_iter()
        .map(|b| pk::packet(74, |w| {
            w.vari64(b).u8(2).string("").string("").f32(0.0).u8(0).u8(0);
        }))
        .collect()
}

/// 暗くしてから入れ替えるまでの待ち
pub const FADE_WAIT: std::time::Duration = std::time::Duration::from_millis(300);

/// 元の本体での最後の仕事: 前のワールドの物をクライアントから消すパケットを本人に積み、引き継ぎと最後のバッチを返す。
/// 呼ぶ側（main）は、このあとセッションを外して「抜けた」の後始末をし、入口へ Move を送る。
pub fn depart(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox, mobs: &mut super::mobs::Mobs) -> Option<(Vec<u8>, Vec<u8>)> {
    let uuids: Vec<[u8; 16]> = sessions.values().filter(|s| s.state == State::InGame).map(|s| s.uuid).collect();
    let s = sessions.get_mut(&id)?;
    let mut st = s.stash(shared)?;
    st.moved = true;
    st.dim = s.dim;
    // 乗っていたら降りる（乗り物はその場に残る）
    if let Some((rid, _, _)) = s.body.riding.take() {
        if let Some(m) = mobs.list.get_mut(&rid) {
            super::mobs::ride::forget_rider(m, id);
        }
    }
    // まだ送っていない前のワールドの物は送らない（消すほうを送る）
    if let Some(v) = out.per_conn.get_mut(&id) {
        v.clear();
    }
    s.out.clear();
    let me = s.runtime_id as i64;
    let seen = T.lock().unwrap().as_mut().and_then(|t| t.by_conn.insert(id, Seen::default())).unwrap_or_default();
    // 開いている画面を全部閉じる。「閉じた」は行き先の本体へ届くので、番号を引き継いで、行き先に返事をしてもらう（Session::answer_closed）
    if let Some(c) = s.container.take() {
        s.closing_sent(c.window);
        s.queue(pk::container_close(c.window, 0, true));
    }
    super::players::close_own_screens(s, id, out);
    if let Some(v) = out.per_conn.get_mut(&id) {
        s.out.append(v);
    }
    st.closed = Some(s.closed.clone());
    for b in seen.bosses {
        s.queue(pk::packet(74, |w| {
            // ほかの「消す」と同じく全部の項目を書く（短い形はクライアントが読めず「Block」で切れるおそれ）
            w.vari64(b).u8(2).string("").string("").f32(0.0).u8(0).u8(0);
        }));
    }
    for a in seen.actors {
        if a != me {
            s.queue(pk::remove_actor(a));
        }
    }
    s.queue(pk::player_list_remove(&uuids));
    // karo.display でその人にだけ出していたスコアの表示（仮の目的）
    for p in crate::script::kdisplay::depart_packets(s.runtime_id) {
        s.queue(p);
    }
    // 浮かぶ文字（TextPrimitive）も。行き先の本体は番号を別に数えるので、残すと前のサーバーの文字が消えない（12/21）
    for p in crate::script::host::shape_clear_packets() {
        s.queue(p);
    }
    // 前のワールドのチャンクをクライアントから外す: 遠くを中心にした小さな範囲を送ると、クライアントは範囲の外のチャンクをすべて捨てる。
    // ChangeDimension を送らないので、行き先が送らないチャンク（まだ作っていない所・空の所）に前のワールドの地形が残っていた（12/16 運営の指摘）。
    // 行き先は入ったときに今の位置の範囲を送り直す
    let far = [s.position[0].floor() as i32 + 2_000_000, s.position[1].floor() as i32, s.position[2].floor() as i32];
    s.queue(pk::network_chunk_publisher_update(far, 16));
    {
        let sb = shared.ws.scoreboard.lock().unwrap();
        let mut done: Vec<&str> = vec![];
        for (obj, _) in sb.display.values() {
            if !done.contains(&obj.as_str()) {
                done.push(obj);
                s.queue(pc::remove_objective(obj));
            }
        }
    }
    for e in s.body.effects.list.clone() {
        s.queue(super::effects::mob_effect_remove(s.runtime_id, e.id, s.client_tick));
    }
    s.queue(pc::set_title(0, "", [0, 0, 0]));
    s.queue(pc::stop_sound("", true));
    s.queue(pc::player_fog(&[]));
    if s.input_locks != 0 {
        s.queue(super::cmd_more::input_locks_pk(0));
    }
    if s.camera_preset.is_some() {
        s.queue(super::cmd_more::camera_clear_pk());
    }
    s.save_data(shared);
    let last = s.take_batch().unwrap_or_default();
    Some((st.encode(), last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_add_remove() {
        // AddActor・AddItemActor: 見出し・vari64 unique
        let add = pk::packet(13, |w| {
            w.vari64(77).varu64(77).string("minecraft:pig");
        });
        assert_eq!(parse(&add), Some((77, true, false)));
        assert_eq!(parse(&pk::remove_actor(77)), Some((77, false, false)));
        let big = (PLAYER_BASE + 5) as i64;
        assert_eq!(parse(&pk::remove_actor(big)), Some((big, false, false)));
        // AddPlayer: uuid・名前・varu64 runtime id
        let ap = pk::packet(12, |w| {
            w.uuid([3; 16]).string("Alice").varu64(PLAYER_BASE + 9).string("");
        });
        assert_eq!(parse(&ap), Some(((PLAYER_BASE + 9) as i64, true, false)));
        // BossEvent: 出す 0・消す 2・それ以外（割合など）は見ない
        let boss = |ev: u8| {
            pk::packet(74, |w| {
                w.vari64(-5).u8(ev).string("x");
            })
        };
        assert_eq!(parse(&boss(0)), Some((-5, true, true)));
        assert_eq!(parse(&boss(2)), Some((-5, false, true)));
        assert_eq!(parse(&boss(4)), None);
        assert_eq!(parse(&pk::set_time(5)), None);
    }

    #[test]
    fn transfer_map() {
        let m = "play.example.jp:19132=earth, res.example.jp=shigen1";
        assert_eq!(route_in(m, "play.example.jp", 19132).as_deref(), Some("earth"));
        assert_eq!(route_in(m, "PLAY.example.jp", 19132).as_deref(), Some("earth"));
        assert_eq!(route_in(m, "play.example.jp", 19133), None);
        assert_eq!(route_in(m, "res.example.jp", 5).as_deref(), Some("shigen1"));
        assert_eq!(route_in(m, "other", 19132), None);
        assert_eq!(route_in("", "a", 1), None);
    }

    #[test]
    fn tracks_per_conn() {
        enable();
        bind(900_001, PLAYER_BASE + 900_001);
        sent_conn(900_001, &pk::packet(13, |w| {
            w.vari64(11).varu64(11);
        }));
        sent_rid(PLAYER_BASE + 900_001, &pk::packet(15, |w| {
            w.vari64(12).varu64(12);
        }));
        sent_conn(900_001, &pk::remove_actor(11));
        let seen = T.lock().unwrap().as_mut().unwrap().by_conn.remove(&900_001).unwrap();
        assert_eq!(seen.actors.into_iter().collect::<Vec<_>>(), vec![12]);
        unbind(900_001);
    }
}
