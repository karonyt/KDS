//! プレイヤー同士: 入った・動いた・チャット・抜けた を全員に配る。

use super::inventory as inv;
use super::session::{Event, Session, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets::{self as pk, AddPlayer, ListEntry};
use std::collections::HashMap;

/// 位置を配る相手を先に絞るための、入っている人の持っているチャンクの四角（Session::view_box）。
/// 12/12: 散らばった 200 人で、動いた人ごとに全員の Session を引いて wants_chunk_in を見ていた（200×200 回・Session が大きく遅い）
struct Viewer {
    id: ConnId,
    dim: i32,
    ox: i32,
    oz: i32,
    half: i32,
    outside: bool,
}

impl Viewer {
    /// このチャンクを持っているかもしれないか（false なら wants_chunk_in も必ず false）
    fn may_have(&self, dim: i32, x: i32, z: i32) -> bool {
        self.dim == dim && (self.outside || ((x - self.ox).abs() <= self.half && (z - self.oz).abs() <= self.half))
    }
}

fn viewers(sessions: &HashMap<ConnId, Session>) -> Vec<Viewer> {
    sessions
        .iter()
        .filter(|(_, o)| o.state == State::InGame)
        .map(|(&id, o)| {
            let (dim, ox, oz, half, outside) = o.view_box();
            Viewer { id, dim, ox, oz, half, outside }
        })
        .collect()
}

pub struct Outbox {
    /// 接続ごとに送るパケット（まとめる前）。
    /// 送る人ごとに、パケットを長さ付きで並べた 1 本（batch::append）
    /// （速いハッシュ・中身は空にして使い回す）
    pub per_conn: crate::game::redstone::kind::Map<ConnId, Vec<u8>>,
    /// あとで入っている（同じ次元の）全員へ送るもの（次元, パケット）
    later: Vec<(i32, Vec<u8>)>,
}

impl Outbox {
    pub fn new() -> Self {
        Self { per_conn: Default::default(), later: vec![] }
    }
    /// p は Vec でも &[u8] でもよい（配るときは clone せずに参照で渡す）
    pub fn push(&mut self, to: ConnId, p: impl AsRef<[u8]>) {
        super::moving::sent_conn(to, p.as_ref());
        crate::proto::batch::append(self.per_conn.entry(to).or_default(), p.as_ref());
    }
    /// あとで、今の次元（src/game/dim.rs）にいる全員へ
    pub fn broadcast_later(&mut self, p: Vec<u8>) {
        self.later.push((super::dim::current(), p));
    }
    pub fn flush_broadcasts(&mut self, sessions: &HashMap<ConnId, Session>) {
        for (d, p) in std::mem::take(&mut self.later) {
            let at = chunk_of(&p);
            for (&id, s) in sessions.iter() {
                if s.state == State::InGame && s.dim == d && at.is_none_or(|(x, z)| s.wants_chunk_in(d, x, z)) {
                    self.push(id, &p);
                }
            }
        }
    }
    /// 今の次元（src/game/dim.rs）にいる全員へ（except を除く）。ブロック・音・エンティティの動きなど場所のあるもの。
    /// ブロックの場所を持つパケット（chunk_of）は、そのチャンクを持っている人だけへ（12/21 クライアントのラグ。前は同じ次元の
    /// 全員へ送っていて、遠くの回路・畑のブロックの更新を全員が受け取っていた。持っていないチャンクの更新はクライアントが捨てる。
    /// 送る範囲に入ったチャンクは送る前から持っている扱いなので、読み出し中の更新も届く）
    pub fn broadcast(&mut self, sessions: &HashMap<ConnId, Session>, p: &[u8], except: Option<ConnId>) {
        let d = super::dim::current();
        let at = chunk_of(p);
        for (&id, s) in sessions.iter() {
            if s.state == State::InGame && s.dim == d && Some(id) != except && at.is_none_or(|(x, z)| s.wants_chunk_in(d, x, z)) {
                self.push(id, p);
            }
        }
    }
    /// 次元を問わず入っている全員へ（except を除く）。チャット・死亡のメッセージ・スコアボード・天気など
    pub fn broadcast_all(&mut self, sessions: &HashMap<ConnId, Session>, p: &[u8], except: Option<ConnId>) {
        for (&id, s) in sessions.iter() {
            if s.state == State::InGame && Some(id) != except {
                self.push(id, p);
            }
        }
    }
}

/// 見る人（接続）・見られる人（runtime id）ごとに、最後に送った装備 3 つ（手・左手・防具）の xxhash（Event::Equipment）
static EQUIP_SENT: std::sync::Mutex<Option<HashMap<(ConnId, u64), [u64; 3]>>> = std::sync::Mutex::new(None);

/// 見えなくなった・抜けた人の分を捨てる（本体の回りから）。出し直し（reshow）で装備を送ったときも、その組を忘れる
pub fn equip_forget(alive: impl Fn(ConnId, u64) -> bool) {
    if let Some(m) = EQUIP_SENT.lock().unwrap().as_mut() {
        m.retain(|&(c, r), _| alive(c, r));
    }
}

/// 場所が決まっているパケットのチャンク（broadcast で、そのチャンクを持っている人だけへ送るため）。
/// ブロックの更新（21・110・172）・ブロックの動き（26）・ブロックエンティティ（56）・粒子の LevelEvent（25。2000 以上。
/// 1000 台の音には遠くでも聞こえる物があるので絞らない）・粒子（118）・音（123。全体に聞こえる物は絞らない）。ほかは None（今までどおり全員へ）
pub(crate) fn chunk_of(p: &[u8]) -> Option<(i32, i32)> {
    let mut r = crate::proto::io::Reader::new(p);
    let id = crate::proto::batch::read_header(&mut r).ok()?;
    match id {
        21 | 26 | 56 | 110 => {
            let b = r.block_pos().ok()?;
            Some((b[0] >> 4, b[2] >> 4))
        }
        172 => {
            // 位置はサブチャンクの角（ブロックの座標。packets.rs update_sub_chunk_blocks）
            let b = r.block_pos().ok()?;
            Some((b[0] >> 4, b[2] >> 4))
        }
        25 => {
            let t = r.vari32().ok()?;
            if t < 2000 {
                return None;
            }
            let x = r.f32().ok()?;
            let _y = r.f32().ok()?;
            let z = r.f32().ok()?;
            if !x.is_finite() || !z.is_finite() {
                return None;
            }
            Some(((x.floor() as i32) >> 4, (z.floor() as i32) >> 4))
        }
        118 => {
            // SpawnParticleEffect: 次元（u8）・エンティティ（varint64）・位置（アドオンの spawnParticle。12/21 Earth で 10 分 16 万回）
            r.u8().ok()?;
            r.vari64().ok()?;
            let x = r.f32().ok()?;
            let _y = r.f32().ok()?;
            let z = r.f32().ok()?;
            if !x.is_finite() || !z.is_finite() {
                return None;
            }
            Some(((x.floor() as i32) >> 4, (z.floor() as i32) >> 4))
        }
        123 => {
            // LevelSoundEvent: 名前・位置・extra・エンティティ・子ども・全体に聞こえる（DisableRelativeVolume。ウィザーなど）
            r.string().ok()?;
            let x = r.f32().ok()?;
            let _y = r.f32().ok()?;
            let z = r.f32().ok()?;
            r.vari32().ok()?;
            r.string().ok()?;
            r.bool().ok()?;
            if r.bool().ok()? || !x.is_finite() || !z.is_finite() {
                return None;
            }
            Some(((x.floor() as i32) >> 4, (z.floor() as i32) >> 4))
        }
        _ => None,
    }
}

#[cfg(test)]
mod chunk_of_tests {
    use super::chunk_of;
    #[test]
    fn positions() {
        assert_eq!(chunk_of(&crate::proto::packets::update_block([-17, 64, 33], 5)), Some((-2, 2)));
        let le = crate::proto::packets::packet(25, |w| {
            w.vari32(2001).f32(-0.5).f32(70.0).f32(16.0).vari32(0);
        });
        assert_eq!(chunk_of(&le), Some((-1, 1)));
        let snd = crate::proto::packets::packet(25, |w| {
            w.vari32(1023).f32(0.0).f32(0.0).f32(0.0).vari32(0);
        });
        assert_eq!(chunk_of(&snd), None);
        assert_eq!(chunk_of(&crate::game::blocks::sound("random.click", [40, 5, -1], 0)), Some((2, -1)));
        let global = crate::proto::packets::packet(123, |w| {
            w.string("mob.wither.spawn").vec3([0.0, 0.0, 0.0]).vari32(-1).string("").bool(false).bool(true).i64(-1).bool(false);
        });
        assert_eq!(chunk_of(&global), None);
        assert_eq!(chunk_of(&crate::proto::packets_cmd::spawn_particle(0, [-33.0, 5.0, 100.0], "x")), Some((-3, 6)));
        assert_eq!(chunk_of(&crate::proto::packets_cmd::spawn_particle_molang(1, [16.0, 5.0, -0.5], "x", "[]")), Some((1, -1)));
        assert_eq!(chunk_of(&crate::proto::packets::packet(9, |w| {
            w.u8(1);
        })), None);
    }
}

/// その人の PlayerList（追加）。1 回だけ作って覚える（session.rs の list_pk）
fn list_pk(s: &Session) -> &Vec<u8> {
    s.list_pk.get_or_init(|| pk::player_list_add(&[list_entry(s)]))
}

fn list_entry(s: &Session) -> ListEntry<'_> {
    ListEntry {
        uuid: s.uuid,
        entity_unique_id: s.runtime_id as i64,
        username: &s.identity.display_name,
        xuid: &s.identity.xuid,
        build_platform: s.client.device_os as i32,
        skin: &s.skin,
    }
}

fn add_player_pk(s: &Session) -> Vec<u8> {
    pk::add_player(&AddPlayer {
        uuid: s.uuid,
        username: &s.identity.display_name,
        runtime_id: s.runtime_id,
        unique_id: s.runtime_id as i64,
        // AddPlayer の位置は足元（BDS 1.26.70.3: AddPlayer y=71 のすぐあとに MovePlayer y=72.62。12/14 tp の bot で確認）。
        // 前は目の高さをそのまま入れていて、止まっている人（MovePlayer が来ない）は 1.62 浮いたまま、
        // テレポートしてきた人には周りの人が空中で固まって見えた（12/14 運営）
        position: [s.position[0], s.position[1] - 1.62, s.position[2]],
        pitch: s.pitch,
        yaw: s.yaw,
        game_type: s.game_mode,
        build_platform: s.client.device_os as i32,
        meta: s.body.meta(),
    })
}

/// AddPlayer のすぐあとに今の位置（目の高さ・地面の上）を MovePlayer で（BDS と同じ並び）
fn after_add_pk(s: &Session) -> Vec<u8> {
    pk::move_player(s.runtime_id, s.position, s.pitch, s.yaw, s.head_yaw, true, s.tick)
}

/// 出し直したときに乗っている物とのつながり（モブ・ボートなど。1 = 乗る人）
fn riding_link_pk(s: &Session) -> Option<Vec<u8>> {
    s.body.riding.map(|(rid, _, _)| pk::set_actor_link(rid as i64, s.runtime_id as i64, 1, false, true))
}

/// セッションに溜まった出来事を処理して、配るパケットを積む。
/// 入れ替えで引き継いだ人の「入った」をスクリプトへ渡すまでの、起動からの秒数（Earth の core-mirror の読み込みは約 12 秒）
const LATE_JOIN_SECS: f32 = 25.0;
/// 入った・別のサーバーから移ってきた人が傷を受けない秒数（survival.rs）。アドオン（SoloLeveling）がハンター HP と
/// ダンジョンの部屋を付け直すのは入ってから約 4.4 秒後で、その前に敵に殴られるとバニラの体力 20 で死んだ
/// （12/19 12:05:17 #1587 ダンジョン 2。入って 0.6 秒後に mc:sl_mob_319 に倒された。resume は 12:05:21）。
pub(crate) const JOIN_GUARD_SECS: f32 = 10.0;
/// 入れ替えで引き継いだ人が傷を受けない、起動からの秒数（アドオンがハンター HP などを読み直すまで。survival.rs）
pub(crate) const SWAP_GUARD_SECS: f32 = LATE_JOIN_SECS + 5.0;

/// この本体が動き始めてからの秒数（最初に呼ばれた時から数える）
pub(crate) fn uptime_secs() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f32()
}

pub fn process(
    sessions: &mut HashMap<ConnId, Session>,
    shared: &super::session::Shared,
    tick: u64,
    out: &mut Outbox,
    ents: &mut super::entities::Entities,
    rng: &mut super::items::Rng,
) {
    for s in sessions.values_mut() {
        s.tick = tick;
    }
    // 入れ替えで引き継いだ人の「入った」は、起動から LATE_JOIN_SECS 秒たってからスクリプトへ渡す
    if uptime_secs() >= LATE_JOIN_SECS {
        for s in sessions.values() {
            if s.late_join {
                crate::script::on_join(s);
            }
        }
        for s in sessions.values_mut() {
            s.late_join = false;
        }
    }
    // スクリプトの before イベントが読むワールドの入口（src/script/events.rs）
    crate::script::events::frame(sessions, shared, out, ents, rng, tick);
    // 槍を構えて走っている人の突進の当たり（spear.rs）
    super::spear::tick(sessions, shared, ents, out, rng);
    // ブロックに乗っている人: ブロックが変わった・テレポートした人を降ろす（block_seat.rs）
    super::block_seat::tick(sessions, shared, out);
    // 予約したボタン・燃えているかまど・開いている入れ物だけ進める
    for d in crate::game::dim::all() {
        let _dim = super::dim::enter(d);
        super::blocks::tick(sessions, shared, tick, out);
        if shared.worlds.is_empty() {
            break;
        }
    }
    let ids: Vec<ConnId> = sessions.keys().copied().collect();
    let t_all = std::time::Instant::now();
    // 見る人の四角（動いた以外の出来事のあとは作り直す: チャンクを送り直す・次元を移る・入る・抜ける）
    let mut view: Vec<Viewer> = vec![];
    let mut view_dirty = true;
    let mut cost: Vec<(&'static str, f32, u32)> = vec![];
    for id in ids {
        let events = std::mem::take(&mut sessions.get_mut(&id).unwrap().events);
        // 「殴る・投げる・壊す → 持ち替える」が 1 tick にまとめて届いたとき（素早い持ち替え・通信の遅れ）、出来事を届いた時の手の枠で扱う。
        // BDS は届いた順に 1 つずつ扱う（1.26.70.3 の実測 12/24・bp/KaroSlotT）。前は最後の手で全部を扱い、剣で殴った直後に替えると素手の傷になり、
        // 投げた雪玉は出なかった
        let mut hand = events.iter().find_map(|e| if let Event::Hand(before, _) = e { Some(*before) } else { None });
        let mut lent: Option<(u8, u8)> = None; // （本当の枠, 扱っている間の枠）
        for ev in events {
            give_back_hand(sessions, id, &mut lent, &mut hand);
            if let Event::Hand(_, now) = ev {
                hand = Some(now);
                continue;
            }
            if let (Some(h), Some(s)) = (hand, sessions.get_mut(&id)) {
                lent = Some((std::mem::replace(&mut s.inv.held_slot, h), h));
            }
            let t_ev = std::time::Instant::now();
            let ev_name = ev.name();
            if matches!(ev, Event::Moved) {
                if view_dirty {
                    view = viewers(sessions);
                    view_dirty = false;
                }
            } else {
                view_dirty = true;
            }
            let _cost = CostGuard { t: t_ev, name: ev_name, cost: &mut cost as *mut _ };
            let me = &sessions[&id];
            // この人の次元で処理する（ワールド・近くへ配るもの。src/game/dim.rs）
            let _dim = super::dim::enter(me.dim);
            match ev {
                Event::Joined => {
                    // スクリプト（playerJoin・playerSpawn。src/script）。入れ替え直後に引き継いだ人は、アドオン（Earth の core-mirror）が
                    // Core のデータを読み終わるまで待つ。待たずに渡すと「サーバのデータを読み込み中です」で切断された（12/16 運営）
                    if me.resumed && uptime_secs() < LATE_JOIN_SECS {
                        // 出来事（playerJoin・playerSpawn）は待たせるが、スクリプトからは今から見えるようにする（#1577）
                        crate::script::register_player(me);
                        if let Some(m) = sessions.get_mut(&id) {
                            m.late_join = true;
                        }
                    } else {
                        crate::script::on_join(me);
                    }
                    let me = &sessions[&id];
                    crate::plugins::on_join(me);
                    crate::script::events::bind_conn(id, me.runtime_id);
                    // 自分を全員（自分も含む）の一覧へ。ほかの人を自分へ。
                    let my_list = list_pk(me).clone();
                    let my_add = add_player_pk(me);
                    let my_mv = after_add_pk(me);
                    let my_link = riding_link_pk(me);
                    let join_msg = pk::text_translate("§e%multiplayer.player.joined", &[me.identity.display_name.as_str()]);
                    for (&other, o) in sessions.iter() {
                        if o.state != State::InGame {
                            continue;
                        }
                        out.push(other, &my_list);
                        // 本人には出さない（BDS 1.26.66.1 も本人へは送らない。12/8 ロビー 3 人で確認）
                        if (!me.resumed || me.moved_in) && other != id {
                            out.push(other, &join_msg);
                        }
                        // 体を見せ合うのは同じ次元の人だけ
                        if other != id && o.dim == me.dim {
                            // 入れ替えのあと: 相手の画面には前の自分が残っているので、消してから出し直す
                            if me.resumed || o.resumed {
                                out.push(other, pk::remove_actor(me.runtime_id as i64));
                            }
                            out.push(other, &my_add);
                            out.push(other, &my_mv);
                            if let Some(l) = &my_link {
                                out.push(other, l);
                            }
                        }
                        // まだ「入った」を配っていない人（同じ回に入った・引き継いだ人）は、その人の番で送られる
                        if other == id || !o.announced {
                            continue;
                        }
                        // 一覧（肌つき）は次元に関係なく全員分（BDS 1.26.70.3 と同じ）。前は同じ次元の人の分だけで、
                        // ネザー・エンドなど別の次元で入った人は、あとで同じ所へ来た人を一覧に持たず、
                        // AddPlayer が来てもスティーブ（PlayerSkin も当てる相手がない）・見えないことがあった（12/13 Earth）
                        out.push(id, list_pk(o));
                        if o.dim == me.dim {
                            if me.resumed {
                                out.push(id, pk::remove_actor(o.runtime_id as i64));
                            }
                            out.push(id, add_player_pk(o));
                            out.push(id, after_add_pk(o));
                            // ブロックに乗っている人の見えない座席は、つながりより先に出す
                            if let Some(p) = super::block_seat::for_viewer(o) {
                                out.push(id, p);
                            }
                            if let Some(l) = riding_link_pk(o) {
                                out.push(id, l);
                            }
                            for p in inv::equipment_all(o.runtime_id, &o.inv, &shared.tables) {
                                out.push(id, p);
                            }
                            // 眠っている人は眠っている姿で（AddPlayer の状態は既定のまま）
                            if o.body.sleeping.is_some() {
                                out.push(id, pk::set_actor_data_player_meta(o.runtime_id, 0, &o.body.meta()));
                            }
                        }
                    }
                    for p in inv::equipment_all(me.runtime_id, &me.inv, &shared.tables) {
                        out.broadcast(sessions, &p, Some(id));
                    }
                    // AddPlayer を送った相手の「見えている人」に入れる（次の reshow_entering がもう一度送らないように）
                    let (rid, dim) = (me.runtime_id, me.dim);
                    mark_shown_to_dim(sessions, id, rid, dim);
                    ents.show_all(shared, id, out);
                    super::commands::on_join(sessions, shared, id, out);
                    if let Some(me) = sessions.get_mut(&id) {
                        me.announced = true;
                    }
                }
                Event::Moved => {
                    // 毎回配るのは、この人のいるチャンクを持っている（見えている）人だけ。遠くの人へは下で 1 秒に 1 回
                    let p = pk::move_player(me.runtime_id, [me.position[0], me.position[1], me.position[2]], me.pitch, me.yaw, me.head_yaw, true, tick);
                    let (cx, cz) = ((me.position[0].floor() as i32) >> 4, (me.position[2].floor() as i32) >> 4);
                    for v in &view {
                        // まだ AddPlayer を送っていない人（tp で範囲に入ったばかり・出し直しは 5 tick ごと）には送らない。
                        // 前は出し直しより先に MovePlayer が届き、クライアントは知らない runtime id の位置を捨てていた（12/14 bot）
                        if v.id != id && v.may_have(me.dim, cx, cz) && sessions.get(&v.id).is_some_and(|o| o.state == State::InGame && o.wants_chunk_in(me.dim, cx, cz) && o.near_players.as_ref().is_none_or(|n| n.binary_search(&me.runtime_id).is_ok())) {
                            out.push(v.id, &p);
                        }
                    }
                }
                Event::SetBlock(p, rid) => {
                    // 元に戻すだけ（u32::MAX - 1）か、そのまま置く
                    let Some(w) = shared.world() else { continue };
                    if rid != u32::MAX - 1 && may_edit(me, shared, p) && !border_shut(me, shared, p) {
                        let rid = if rid == u32::MAX { shared.air } else { rid };
                        if w.set_block(p, rid, &shared.blocks, shared.air, shared.fallback_block) {
                            let now = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                            out.broadcast(sessions, &pk::update_block(p, now), None);
                            continue;
                        }
                    }
                    let now = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    out.push(id, pk::update_block(p, now));
                }
                Event::Block(mut ev) => {
                    // 手の物は、包みが届いた時の写し。同じ周で先に扱った物で枠の中身が変わっていることがあるので、いまの枠で見直す
                    // （物が替わっていれば断って送り直す。同じ物なら、数も中身もいまの物にする）
                    if let super::blocks::BlockEv::UseOn { pos, face, held: Some(h), slot: Some(sl), .. } = &mut ev {
                        match me.inv.main.get(*sl as usize).cloned().flatten().filter(|n| n.id == h.id && !n.is_empty()) {
                            Some(n) => *h = n,
                            None => {
                                super::blocks::revert_use(shared, out, id, *pos, *face);
                                sessions.get_mut(&id).unwrap().resend_slot(*sl as usize);
                                continue;
                            }
                        }
                    }
                    // スクリプト: playerInteractWithBlock（before で止める・after）。置くときの playerPlaceBlock は blocks/mod.rs
                    let mut after_use = None;
                    // karo の signChange（看板の文字。止めたら元の文字を送り直す・書き換え。src/script/kevents_text.rs）
                    let mut sign_after = None;
                    if let super::blocks::BlockEv::SignEdit(p, data) = &mut ev {
                        // 編集画面を開かせていない看板の文字は受けない（統合版・Java とも）
                        if !super::blocks::sign_may_edit(id, me, *p) {
                            super::blocks::resend_sign(shared, out, id, *p);
                            if let Some(me) = sessions.get_mut(&id) {
                                super::anticheat::flag(me, "開いていない看板", format_args!("{p:?}"));
                            }
                            continue;
                        }
                        match crate::script::kevents_text::sign_before(sessions, shared, id, *p, data, out) {
                            Err(()) => continue,
                            Ok(a) => sign_after = a,
                        }
                    }
                    if let super::blocks::BlockEv::UseOn { pos, face, click, slot, first, quiet, .. } = &ev {
                        if crate::script::events::interact_block_before(me, shared, *pos, *face, *click, *first) {
                            // 客も「何も起きない」と見ていれば、止めても返事をしない（blocks/mod.rs の QUIET）
                            if *quiet {
                                continue;
                            }
                            super::blocks::revert_use(shared, out, id, *pos, *face);
                            let pos = *pos;
                            if let Some(me) = sessions.get_mut(&id) {
                                super::anticheat::movement::note_cancel(me, shared, pos, true);
                            }
                            if let Some(slot) = *slot {
                                sessions.get_mut(&id).unwrap().resend_slot(slot as usize);
                            }
                            continue;
                        }
                        if crate::script::events::wants_any(&[crate::script::events::k::IWB, crate::script::events::k::USE_ON_START, crate::script::events::k::USE_ON_STOP]) {
                            after_use = Some((*pos, *face, *click, me.inv.held().cloned(), *first));
                        }
                    }
                    let _ = (super::blocks::take_unused(), super::blocks::take_placed());
                    let java_use = crate::java::is_java(id) && matches!(ev, super::blocks::BlockEv::UseOn { .. });
                    super::blocks::handle(sessions, shared, id, ev, out, ents, rng);
                    let (unused, put) = (super::blocks::take_unused(), super::blocks::take_placed());
                    if java_use && !unused {
                        if let Some(s) = sessions.get_mut(&id) {
                            crate::java::input::hand_used(s, shared, if put { "Build" } else { "Interact" });
                        }
                    }
                    if let Some((pos, face, click, before, first)) = after_use.filter(|_| !unused) {
                        crate::script::events::interacted_block(&sessions[&id], shared, pos, face, click, before.as_ref(), first);
                    }
                    if let Some(a) = sign_after {
                        crate::script::kevents_text::sign_after(sessions, shared, id, a);
                    }
                }
                Event::CommandBlock(u) => {
                    super::command_block::update(sessions, shared, id, u, out, tick);
                }
                Event::StructureBlock(u) => {
                    let mut w = super::commands::W { sessions, shared, ents, out, rng, tick, depth: 0, ran: 0 };
                    super::structure_block::update(&mut w, id, *u);
                }
                Event::StructureTemplate(q) => {
                    let mut w = super::commands::W { sessions, shared, ents, out, rng, tick, depth: 0, ran: 0 };
                    super::structure_block::template_request(&mut w, id, *q);
                }
                Event::Break(p) => {
                    let Some(w) = shared.world() else { continue };
                    let old = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    // 額縁: 物が入っていれば物だけ落とす（額縁は残す）。叩き落としたすぐあとの「壊す」でも残す
                    if super::blocks::is_frame_rid(shared, old) {
                        let recent = me.body.frame_pop.is_some_and(|(q, t)| q == p && me.body.age < t + 6);
                        if recent || super::blocks::frame_punch(sessions, shared, id, p, out, ents, rng) {
                            super::blocks::resend_frame(shared, p, out, id);
                            continue;
                        }
                    }
                    let me = &sessions[&id];
                    // スクリプトの beforeEvents.playerBreakBlock（止めたら元に戻す。src/script/events.rs）
                    if old != shared.air && crate::script::events::break_before(me, shared, p, old) {
                        eprintln!("[壊す] スクリプトが止めた {} {:?}", me.identity.display_name, p);
                        super::blocks::resend_frame(shared, p, out, id);
                        if let Some(me) = sessions.get_mut(&id) {
                            super::anticheat::movement::note_cancel(me, shared, p, false);
                        }
                        continue;
                    }
                    let held_before = crate::script::events::wants(crate::script::events::k::BREAK).then(|| me.inv.held().cloned()).flatten();
                    let hard = shared.tables.blocks.get(&old).map(|b| b.hardness).unwrap_or(0.0);
                    // 水の中の植物（昆布・海草）を壊したら水が残る
                    let left = match shared.blocks.by_hash(old).map(|b| b.name.as_str()) {
                        Some("minecraft:kelp" | "minecraft:seagrass") => super::blocks::state::of(&shared.blocks, "minecraft:water", &[("liquid_depth", super::blocks::state::V::I(0))]).unwrap_or(shared.air),
                        // 氷・薄氷: 真下が固い物か液体なら水源が残る（blocks/ice.rs・wiki Ice / Frosted Ice）
                        Some("minecraft:ice" | "minecraft:frosted_ice") => {
                            let silk = me.inv.held().and_then(|h| h.nbt.as_ref()).is_some_and(super::items::has_silk_touch);
                            let below = w.layers_at([p[0], p[1] - 1, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or((shared.air, shared.air));
                            super::blocks::ice::water_left(shared, old, below, silk, me.game_mode == 0 || me.game_mode == 2, super::dim::current()).unwrap_or(shared.air)
                        }
                        _ => shared.air,
                    };
                    // 岩盤など壊せない物はクリエイティブだけ
                    let ok = old != shared.air
                        && (may_edit(me, shared, p) || adventure_may_break(me, shared, p, old))
                        && !border_shut(me, shared, p)
                        && !me.ability_denied(crate::proto::packets::ability::MINE)
                        // 火・魂の火は表の硬さが -1（壊せない扱い）だが、叩けば誰でも消せる（BDS 1.26.70.3・wiki Fire。12/19 火が消せない件）
                        && (me.game_mode == 1 || hard >= 0.0 || matches!(shared.blocks.by_hash(old).map(|b| b.name.as_str()), Some("minecraft:fire" | "minecraft:soul_fire")))
                        && w.set_block(p, left, &shared.blocks, shared.air, shared.fallback_block);
                    let now = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    if !ok {
                        eprintln!("[壊す] 壊せない {} {:?} old={old} 許可={} 能力で禁止={} モード={} 硬さ={hard}", me.identity.display_name, p, may_edit(me, shared, p), me.ability_denied(crate::proto::packets::ability::MINE), me.game_mode);
                        super::anticheat::blocks::blog(me, "壊せない(Event::Break)", p, format_args!("old={old} may_edit={} denied={}", may_edit(me, shared, p), me.ability_denied(crate::proto::packets::ability::MINE)));
                        if std::env::var_os("KARO_DEBUG").is_some() {
                            eprintln!("壊せない: {:?} {} mode={} hard={hard} pos={:?} hp={} perm={:?} denied={}", p, shared.blocks.by_hash(old).map(|b| b.name.as_str()).unwrap_or("?"), me.game_mode, me.position, me.health, me.permission, denied(me, shared, p));
                        }
                        super::blocks::resend_frame(shared, p, out, id);
                        continue;
                    }
                    out.broadcast(sessions, &pk::update_block(p, now), None);
                    // ひびを消し、壊れる音と粒（LevelEvent 2001 = 壊れる粒、data はブロック）。壊した本人にも送る
                    out.broadcast(sessions, &pk::level_event(3601, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], 0), None);
                    // 火・魂の火は壊れる粒を出さず、消える音だけ（12/12 資源4: ブロックのように壊れて見えた。BDS は extinguish.fire の音）
                    if matches!(shared.blocks.by_hash(old).map(|b| b.name.as_str()), Some("minecraft:fire" | "minecraft:soul_fire")) {
                        out.broadcast(sessions, &crate::game::blocks::sound_at("extinguish.fire", [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], -1), None);
                    } else {
                        out.broadcast(sessions, &pk::level_event(2001, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], old as i32), None);
                    }
                    let survival = me.game_mode == 0;
                    let mut drops = vec![];
                    let by_silk = me.inv.held().and_then(|h| h.nbt.as_ref()).is_some_and(super::items::has_silk_touch);
                    if survival {
                        let held = me.inv.held().cloned();
                        let tool = held_tool(shared, held.as_ref(), old);
                        let pickaxe = tool.as_ref().is_some_and(|(t, _)| t == "pickaxe");
                        let (d, mut xp) = shared.tables.drops_with_tool(old, held.as_ref(), tool, rng);
                        drops = d;
                        if !shared.body.gamerules.bool("dotiledrops") {
                            drops.clear();
                        }
                        // karo.beforeEvents.blockDrops: そのブロック自身のドロップと経験値を書き換え・取り消し（src/script/kevents_drops.rs）
                        if crate::script::kevents_drops::wanted() {
                            crate::script::kevents_drops::block_drops(me, shared, p, old, held.as_ref(), &mut drops, &mut xp);
                        }
                        // モンスタースポナーは 15〜43・自然のクリーキングハートは 20〜24（blocks/spawner.rs）
                        xp += shared.blocks.by_hash(old).map(|b| super::blocks::spawner::break_xp(&b.name, b.states.int("natural") == Some(1), pickaxe, rng)).unwrap_or(0);
                        // 経験値のオーブ・掘る疲れ（player.json の exhaustion_values.mine）
                        if xp > 0 {
                            ents.orbs.spawn(shared, sessions, out, [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], xp, rng);
                        }
                        super::survival::exhaust(sessions.get_mut(&id).unwrap(), shared, crate::game::bp::entity::player_vals().ex.mine);
                        if std::env::var_os("KARO_DEBUG").is_some() {
                            eprintln!("壊す: {:?} {} → ドロップ {:?}", p, shared.blocks.by_hash(old).map(|b| b.name.as_str()).unwrap_or("?"), drops.iter().map(|d| (shared.tables.name(d.id).to_string(), d.count)).collect::<Vec<_>>());
                        }
                    }
                    // ブロックエンティティ・もう片方・支えの無くなったもの（src/game/blocks）
                    super::redstone::trip_cut(shared, sessions[&id].dim, p, old, sessions[&id].inv.held().is_some_and(|h| shared.tables.name(h.id) == "minecraft:shears"));
                    super::blocks::broken(sessions, shared, p, old, survival, Some((id, by_silk)), &mut drops, out, ents, rng);
                    // 金のブロック・箱を壊すと、まわりのピグリンが怒る（mobs/piglin.rs）
                    if let Some(b) = shared.blocks.by_hash(old) {
                        super::mobs::piglin::broke(&mut ents.mobs, sessions, &b.name, p, sessions[&id].dim);
                    }
                    for d in drops {
                        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                        let pos = [p[0] as f32 + 0.25 + rng.f32() * 0.5, p[1] as f32 + 0.25 + rng.f32() * 0.5, p[2] as f32 + 0.25 + rng.f32() * 0.5];
                        ents.spawn_item(shared, sessions, out, d, pos, v, 10);
                    }
                    if survival {
                        // 道具の耐久を減らす
                        wear_held(sessions.get_mut(&id).unwrap(), shared, out, id, hard);
                    }
                    crate::script::events::broke(&sessions[&id], shared, p, old, held_before.as_ref());
                    // 安全策（12/15 ゴーストブロック）: 壊したあとのイベント・スクリプトで位置のブロックが入れ替わっていたら、壊した本人へ本当の状態を送り直す
                    let after = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
                    if after != now {
                        super::blocks::resend_frame(shared, p, out, id);
                    }
                }
                Event::Drop(stacks) => {
                    let (pos, yaw, pitch) = (me.position, me.yaw, me.pitch);
                    let (ry, rp) = (yaw.to_radians(), pitch.to_radians());
                    let dir = [-ry.sin() * rp.cos(), -rp.sin(), ry.cos() * rp.cos()];
                    let mut made = vec![];
                    for st in stacks {
                        let v = [dir[0] * 0.3, dir[1] * 0.3 + 0.1, dir[2] * 0.3];
                        let n0 = ents.items.len();
                        ents.spawn_item(shared, sessions, out, st, [pos[0], pos[1] - 0.3, pos[2]], v, 40);
                        // 出した物（番号は増えるだけなので、いちばん大きいもの）
                        if ents.items.len() > n0 {
                            if let Some(&r) = ents.items.keys().max() {
                                made.push(r);
                            }
                        }
                    }
                    crate::script::events::dropped(&sessions[&id], sessions, ents, &made);
                }
                Event::Hurt => {
                    out.broadcast(sessions, &pk::actor_event(me.runtime_id, 2, me.body.hurt_cause), None);
                }
                Event::Died(death) => {
                    crate::script::events::player_died(me, death.key);
                    let name = me.identity.display_name.clone();
                    let pos = death.pos;
                    // 死んだ本人にも送る（BDS 1.26.66 は本人にも ActorEvent 3 を送る。12/8 gt-join earthplay の k1 で撮った）
                    out.broadcast(sessions, &pk::actor_event(me.runtime_id, 3, 0), None);
                    // showdeathmessages が切ってあれば出さない
                    if shared.body.gamerules.bool("showdeathmessages") {
                        let msg = match &death.killer {
                            Some(k) => pk::text_translate(death.key, &[&name, k]),
                            None => pk::text_translate(death.key, &[&name]),
                        };
                        out.broadcast_all(sessions, &msg, None);
                    }
                    eprintln!("死亡: {name} ({} {:?}) 経験値 {}", death.key, death.killer, death.xp);
                    if death.xp > 0 {
                        ents.orbs.spawn(shared, sessions, out, [pos[0], pos[1] - 1.3, pos[2]], death.xp, rng);
                    }
                    for d in death.drops {
                        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
                        ents.spawn_item(shared, sessions, out, d, [pos[0], pos[1] - 1.3, pos[2]], v, 40);
                    }
                    // 死んだときに起きる効果（風の力・機織り・滲み出し）は次のモブの tick で
                    if !death.fx.is_empty() {
                        ents.mobs.bursts.push(super::mobs::effect_fx::Burst { pos: [pos[0], pos[1] - 1.62, pos[2]], dim: me.dim, fx: death.fx });
                    }
                    let me = sessions.get_mut(&id).unwrap();
                    me.send_inventory(shared);
                    let eq = inv::mob_equipment(me.runtime_id, &None, me.inv.held_slot, 0, &shared.tables);
                    out.broadcast(sessions, &eq, Some(id));
                }
                Event::BeaconPay(p, a, b) => {
                    super::beacon::pay(shared, sessions, p, a, b, out);
                }
                Event::Respawned => {
                    crate::script::on_respawn(me);
                    // 倒れた姿を消して、出し直す
                    let rm = pk::remove_actor(me.runtime_id as i64);
                    let add = add_player_pk(me);
                    let mv = after_add_pk(me);
                    for (&other, o) in sessions.iter() {
                        if other != id && o.state == State::InGame && o.dim == me.dim {
                            out.push(other, rm.clone());
                            out.push(other, add.clone());
                            out.push(other, &mv);
                        }
                    }
                }
                Event::Attack(target, click) => {
                    // 読み込み画面が開いている間は殴れない（BDS と同じ）
                    if sessions.get(&id).is_some_and(|s| s.join_loading()) {
                        continue;
                    }
                    // チート対策: 自分を殴る・届かない・連打・キルオーラ（src/game/anticheat/combat.rs）
                    if !crate::game::anticheat::combat::check_attack(sessions, shared, ents, id, target) {
                        continue;
                    }
                    // スクリプト: beforeEvents.playerItemAttackEntity（止める）・afterEvents.entityHitEntity・傷の相手（src/script/events.rs）
                    if crate::script::active() && crate::script::events::attack(sessions, shared, ents, id, target) {
                        continue;
                    }
                    if super::mobs::arrows::punch(ents, sessions, shared, id, target, out) {
                        // 飛び道具を殴った（跳ね返す・止める・壊す）
                    } else if ents.mobs.has(target) {
                        super::mobs::player_attack(ents, sessions, shared, id, target, click, out, rng);
                    } else {
                        super::combat::attack(sessions, shared, id, target, out);
                    }
                    crate::script::events::clear_damager();
                }
                Event::EnderEye(slot) => {
                    super::mobs::eye::throw(ents, sessions, shared, id, slot as usize, out, rng);
                }
                Event::Throw(kind) => {
                    super::mobs::thrown::throw(ents, sessions, shared, id, kind, out);
                }
                Event::Fish => {
                    super::mobs::fishing::use_rod(ents, sessions, shared, id, out, rng);
                }
                Event::FramePunch(p) => {
                    super::blocks::frame_punch(sessions, shared, id, p, out, ents, rng);
                }
                Event::PingResult(to, ms) => {
                    let name = me.identity.display_name.clone();
                    let col = if ms < 80.0 { "§a" } else if ms < 200.0 { "§e" } else { "§c" };
                    out.push(to, pk::text_raw(&format!("§7ping§r {name}: {col}{ms:.0} ms")));
                }
                Event::Crack(p, start) => {
                    let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
                    if !start {
                        out.broadcast(sessions, &pk::level_event(3601, c, 0), None);
                        continue;
                    }
                    let Some(w) = shared.world() else { continue };
                    let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    let ticks = super::anticheat::blocks::need_ticks(me, shared, b); // 水中・空中の ×5 も入れる（12/12 資源4: 水中でもひびが地上の速さで進み、掘れなかった）
                    if ticks > 0.0 {
                        out.broadcast(sessions, &pk::level_event(3600, c, (65535.0 / ticks) as i32), None);
                    }
                }
                Event::PickBlock(p, nbt) => {
                    super::pick::block(sessions, shared, id, p, nbt, out);
                }
                Event::PickEntity(rid, _nbt) => {
                    super::pick::entity(sessions, shared, ents, id, rid, out);
                }
                Event::Shoot(power) => {
                    super::mobs::player_shoot(ents, sessions, shared, id, power, out, rng);
                }
                Event::BpShoot(def, mult) => {
                    super::mobs::custom_ai::player_launch(ents, sessions, shared, id, &def, mult, out);
                }
                Event::CrossbowShoot => {
                    super::mobs::arrows::crossbow_shoot(ents, sessions, shared, id, out, rng);
                }
                Event::Stab => super::spear::stab(ents, sessions, shared, id, out, rng),
                Event::ThrowTrident => {
                    super::mobs::arrows::throw_trident(ents, sessions, shared, id, out);
                }
                Event::Firework(at, tag) => match at {
                    Some(p) => super::mobs::firework::use_on_block(ents, sessions, shared, id, p, tag, out, rng),
                    None => {
                        let p = me.position;
                        super::mobs::firework::launch(ents, sessions, shared, Some(id), p, tag, Some(id), out, rng);
                    }
                },
                Event::NpcRequest(b) => {
                    let (npc, req, cmd, action, scene) = *b;
                    super::mobs::npc::on_request(ents, sessions, id, npc, req, &cmd, action, &scene, out);
                }
                Event::Hover(_) | Event::Pick => {
                    // 名指し（0 以外）はそのまま。0（本物のクライアントはいつも 0）と向きの変化は、サーバーが視線の先を選ぶ（mobs::pick_entity）
                    let named = me.hover_client;
                    let list = if named != 0 { vec![named] } else { super::mobs::pick_entities(ents, sessions, id) };
                    let mut target = list.first().copied().unwrap_or(0);
                    let mut text = String::new();
                    for x in list {
                        text = super::mobs::interact_text(ents, sessions, shared, id, x, rng);
                        if !text.is_empty() {
                            target = x;
                            break;
                        }
                    }
                    if let Some(m) = sessions.get_mut(&id) {
                        m.pick_target = target;
                    }
                    let me = sessions.get_mut(&id).unwrap();
                    if me.interact_text.as_deref() != Some(text.as_str()) {
                        if std::env::var("KARO_INTERACT_LOG").as_deref() == Ok("1") {
                            eprintln!("触る記録: {target} に合わせた（名指し {named}）→ ボタンの文字 {text:?}");
                        }
                        let p = pk::set_interact_text(me.runtime_id, me.client_tick, &text);
                        me.queue(p);
                        me.interact_text = Some(text);
                    }
                }
                Event::Interact(target, click) => {
                    // スクリプト: playerInteractWithEntity（before で止める・after）
                    let held_before = crate::script::events::wants(crate::script::events::k::IWE).then(|| me.inv.held().cloned()).flatten();
                    if crate::script::active() && crate::script::events::interact_entity(sessions, shared, ents, id, target) {
                        continue;
                    }
                    let did = super::mobs::player_interact(ents, sessions, shared, id, target, click, out, rng);
                    crate::script::events::interacted_entity(sessions, shared, ents, id, target, held_before.as_ref());
                    if did && crate::java::is_java(id) {
                        if let Some(s) = sessions.get_mut(&id) {
                            crate::java::input::hand_used(s, shared, "Interact");
                        }
                    }
                }
                Event::UseAir => {
                    // スクリプトが itemUse を見ているとき（session.rs が回す）: before で止められる・after を積む
                    if crate::script::events::use_before(me, shared) {
                        eprintln!("script: {} の使う（{}）をアドオンの beforeEvents.itemUse が止めた", me.identity.display_name, me.inv.held().map(|h| shared.tables.name(h.id)).unwrap_or("?"));
                        let slot = me.inv.held_slot as usize;
                        sessions.get_mut(&id).unwrap().resend_slot(slot);
                        continue;
                    }
                    crate::script::events::used(me, shared);
                    let s = sessions.get_mut(&id).unwrap();
                    let java_use = crate::java::is_java(id).then(|| crate::java::input::before_use(s, shared));
                    super::survival::click_air(s, shared);
                    if let Some(b) = java_use {
                        crate::java::input::after_use(s, shared, b);
                    }
                    super::mobs::ride::boost(ents, sessions, shared, id, out);
                }
                Event::LegacySlots(lid, slots) => {
                    // legacy の取引が積んだ出来事（上の UseAir など）は処理し終えた: 枠の今の番号を覚える
                    let s = sessions.get_mut(&id).unwrap();
                    s.inv.note_legacy(lid, &slots);
                    // 一覧にある防具・左手の枠は、クライアントが見込みで変えた枠。今の中身を tick の境目に送る（着られなかった =
                    // スクリプトが itemUse を止めた・束縛の呪い・死んでいる、のときに、クライアントだけ着たままにしない。
                    // 着られたときは click_air がもう送っていて、同じ物がもう 1 回届くだけ。PocketMine-MP も一覧の枠は必ず送り直す）
                    for &(c, n) in &slots {
                        match c {
                            super::inventory::cid::ARMOR if (n as usize) < s.inv.armor.len() => s.pending_slots.push(super::session::PENDING_ARMOR + n as usize),
                            super::inventory::cid::OFFHAND => s.pending_slots.push(super::session::PENDING_OFFHAND),
                            _ => {}
                        }
                    }
                }
                Event::RideBoost => super::mobs::ride::boost(ents, sessions, shared, id, out),
                Event::Traded(villager, done) => {
                    super::mobs::traded(ents, sessions, shared, id, villager, &done, out, rng);
                }
                Event::Dismount => {
                    super::mobs::ride::dismount(ents, sessions, id, out);
                }
                Event::DismountTp(to) => {
                    super::mobs::ride::dismount(ents, sessions, id, out);
                    if let Some(t) = sessions.get_mut(&id) {
                        t.teleport(to);
                    }
                }
                Event::Trample(p, fall) => {
                    // 畑に落ちた: Java と同じく「落ちた高さ − 0.5」の確率で土に。スクリプトが karo.beforeEvents.farmlandTrample で止めたら残す
                    let Some(w) = shared.world() else { continue };
                    let cur = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    if shared.blocks.by_hash(cur).is_none_or(|b| b.name != "minecraft:farmland") || rng.f32() >= fall - 0.5 {
                        continue;
                    }
                    if crate::script::kevents::trample_before(me, shared, p, fall, cur) {
                        continue;
                    }
                    let Some(dirt) = shared.blocks.default_of("minecraft:dirt").map(|b| b.network_hash) else { continue };
                    if w.set_block(p, dirt, &shared.blocks, shared.air, shared.fallback_block) {
                        out.broadcast(sessions, &pk::update_block(p, dirt), None);
                    }
                }
                Event::Egg(p, landed) => {
                    // カメの卵が割れる（mobs/crops.rs と同じ見込み）。壊してはいけない所の卵は、畑と同じ karo.beforeEvents.farmlandTrample で止める
                    use super::mobs::crops;
                    if rng.next() % if landed { crops::EGG_FALL } else { crops::EGG_STEP } != 0 {
                        continue;
                    }
                    let Some(w) = shared.world() else { continue };
                    let cur = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
                    let Some(next) = crops::fewer_eggs(shared, cur) else { continue };
                    if crate::script::kevents::trample_before(me, shared, p, 0.0, cur) {
                        continue;
                    }
                    if w.set_block(p, next, &shared.blocks, shared.air, shared.fallback_block) {
                        out.broadcast(sessions, &pk::update_block(p, next), None);
                        out.broadcast(sessions, &crops::egg_fx(p, cur), None);
                    }
                }
                Event::EntityInv(closed) => {
                    super::mobs::ride::inventory_changed(ents, sessions, shared, id, closed, out);
                }
                Event::MountInv(own) => {
                    let mount = sessions[&id].block_seat.is_none() && super::mobs::ride::open_ridden_inventory(ents, sessions, shared, id, out);
                    if !mount && own && super::blocks::ready_screen_for(shared, sessions, id, out) {
                        // 統合版: 持ち物の無い乗り物（ボート・ブタ・飼っていない馬など）では自分の持ち物を開く（前と同じ）
                        let s = sessions.get_mut(&id).unwrap();
                        if !s.inv_opened {
                            s.inv_opened = true;
                            let p = s.position;
                            out.push(id, pk::container_open(0, 0xff, [p[0] as i32, p[1] as i32, p[2] as i32], s.runtime_id as i64));
                        }
                    }
                }
                Event::VehicleMove(rid, pos, yaw) => {
                    // チート対策: 乗り物の瞬間移動（1 回に 10 ブロック以上）は受け取らず、元の位置を送り直す
                    if let Some(m) = ents.mobs.list.get(&rid) {
                        let d = crate::game::anticheat::dist3(m.pos, pos);
                        let c = crate::game::anticheat::cfg();
                        if d > 10.0 && c.movement.on() {
                            let at = m.pos;
                            let s = sessions.get_mut(&id).unwrap();
                            crate::game::anticheat::flag(s, "乗り物の瞬間移動", format_args!("{d:.1} ブロック"));
                            if c.movement.enforce() {
                                out.push(id, crate::proto::packets_cmd::move_actor_absolute(rid, at, 2));
                                continue;
                            }
                        }
                    }
                    super::mobs::ride::client_move(ents, sessions, id, rid, pos, yaw, out);
                }
                Event::Hand(..) => {} // 上で見ている
                Event::Equipment => {
                    // 姿が見えている人（near_players。入った直後でまだ数えていない人も）にだけ送る。見えていない人は、
                    // 見える所へ来たとき reshow_entering が装備ごと出し直す。
                    // 12/21 クライアントのラグ: 前は同じ次元の全員へ送っていて、5 秒ごとの送り直し（session.rs tick % 100 == 37）と
                    // スクリプトの装備の書き換えで、Earth 30 人のとき 1 人あたり毎秒 MobEquipment 約 28・MobArmorEquipment 約 13 が届いていた
                    let rid = me.runtime_id;
                    let pks = inv::equipment_all(rid, &me.inv, &shared.tables);
                    // 同じ相手へ前に送った中身と同じなら送らない（アドオンの書き直し・5 秒ごとの送り直しで同じ物が続いていた）。
                    // ずれの保険として 60 秒に 1 回（5 秒ごとの送り直しの 12 回に 1 回）は必ず送る
                    let hs = pks.each_ref().map(|p| super::blobcache::xxh64(p));
                    let force = (me.tick / 100) % 12 == 0;
                    let mut g = EQUIP_SENT.lock().unwrap();
                    let sent = g.get_or_insert_with(HashMap::new);
                    for (&other, o) in sessions.iter() {
                        if other == id || o.state != State::InGame || o.dim != me.dim {
                            continue;
                        }
                        if o.near_players.as_ref().is_some_and(|v| v.binary_search(&rid).is_err()) {
                            continue;
                        }
                        let last = sent.entry((other, rid)).or_insert([0; 3]);
                        for (i, p) in pks.iter().enumerate() {
                            if force || last[i] != hs[i] {
                                out.push(other, p);
                                last[i] = hs[i];
                            }
                        }
                    }
                }
                ev @ (Event::Broadcast(_) | Event::BroadcastOthers(_)) => {
                    let (p, others) = match ev {
                        Event::Broadcast(p) => (p, false),
                        Event::BroadcastOthers(p) => (p, true),
                        _ => continue,
                    };
                    // 場所のあるもの（音など）はそのチャンクを持っている人だけへ（chunk_of。12/21）
                    let at = chunk_of(&p);
                    for (&other, o) in sessions.iter() {
                        if !(others && other == id) && o.state == State::InGame && o.dim == me.dim && at.is_none_or(|(x, z)| o.wants_chunk_in(me.dim, x, z)) {
                            out.push(other, &p);
                        }
                    }
                }
                Event::BookEdit(r) => {
                    // 本と羽ペン（karo の bookEdit を購読しているときだけここへ来る。src/script/kevents_text.rs）
                    crate::script::kevents_text::book_edit(sessions, shared, id, *r);
                }
                Event::Command(line, origin) => {
                    super::commands::execute(sessions, shared, id, &line, &origin, out, ents, rng, tick);
                }
                Event::SetTime(t) => {
                    shared.time.store(t as i64, std::sync::atomic::Ordering::Relaxed);
                    let p = pk::set_time(t);
                    for (&other, o) in sessions.iter() {
                        if o.state == State::InGame {
                            out.push(other, &p);
                        }
                    }
                }
                Event::DimChanged(old) => {
                    // 乗っていたら、その場に乗り物を残して降りる（降りる位置へは飛ばさない）
                    if let Some((rid, _, _)) = sessions.get_mut(&id).and_then(|s| s.body.riding.take()) {
                        if let Some(m) = ents.mobs.list.get_mut(&rid) {
                            super::mobs::ride::forget_rider(m, id);
                        }
                    }
                    let me = &sessions[&id];
                    // 前の次元の人から自分を消し、新しい次元の人と見せ合う
                    let rm_me = pk::remove_actor(me.runtime_id as i64);
                    let add_me = add_player_pk(me);
                    let mv_me = after_add_pk(me);
                    let eq_me = inv::equipment_all(me.runtime_id, &me.inv, &shared.tables);
                    for (&other, o) in sessions.iter() {
                        if other == id || o.state != State::InGame {
                            continue;
                        }
                        if o.dim == old {
                            out.push(other, rm_me.clone());
                            out.push(id, pk::remove_actor(o.runtime_id as i64));
                        } else if o.dim == me.dim {
                            out.push(other, add_me.clone());
                            out.push(other, &mv_me);
                            if let Some(l) = riding_link_pk(me) {
                                out.push(other, l);
                            }
                            for p in &eq_me {
                                out.push(other, &p);
                            }
                            out.push(id, add_player_pk(o));
                            out.push(id, after_add_pk(o));
                            if let Some(l) = riding_link_pk(o) {
                                out.push(id, l);
                            }
                            for p in inv::equipment_all(o.runtime_id, &o.inv, &shared.tables) {
                                out.push(id, p);
                            }
                        }
                    }
                    let (rid, dim) = (me.runtime_id, me.dim);
                    ents.dim_changed(shared, id, old, me.dim, out);
                    crate::script::events::dim_changed(me, old);
                    mark_shown_to_dim(sessions, id, rid, dim);
                }
                Event::Chat(msg) => {
                    // スクリプトが動いていれば、beforeEvents.chatSend を通してから配る（src/script）
                    if crate::script::on_chat(me, &msg) {
                        continue;
                    }
                    eprintln!("chat: <{}> {}", me.identity.display_name, msg);
                    let p = pk::text_chat(&me.identity.display_name, &msg, &me.identity.xuid);
                    for (&other, o) in sessions.iter() {
                        if o.state == State::InGame {
                            out.push(other, &p);
                        }
                    }
                }
            }
        }
        give_back_hand(sessions, id, &mut lent, &mut hand);
    }
    send_far_moves(sessions, tick, out);
    if tick % 5 == 0 {
        reshow_entering(sessions, shared, out);
    }
    let total = t_all.elapsed().as_secs_f32() * 1000.0;
    if total >= 10.0 {
        cost.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top: Vec<String> = cost.iter().take(5).map(|(n, ms, c)| format!("{n} {ms:.1}ms×{c}")).collect();
        eprintln!("プレイヤーの出来事が重い: {total:.1} ms（{}）", top.join("・"));
    }
}

/// 出来事を扱う間だけ替えていた手の枠を、本当の枠に戻す。出来事の中で枠が変わったとき（ブロックを選ぶ・スクリプトの selectedSlotIndex）は、
/// その枠をそのまま使い、残りの出来事もその枠で扱う
fn give_back_hand(sessions: &mut HashMap<ConnId, Session>, id: ConnId, lent: &mut Option<(u8, u8)>, hand: &mut Option<u8>) {
    let Some((real, while_ev)) = lent.take() else { return };
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.inv.held_slot == while_ev {
        s.inv.held_slot = real;
    } else {
        *hand = None;
    }
}

/// その人の画面の手の中の物（カーソル・作業の枠）を持ち物へ戻し、入らない分を足もとへ落とす（抜ける・入れ替え・止めるとき。Session::return_ui_items）
pub fn return_ui_items(sessions: &mut HashMap<ConnId, Session>, shared: &super::session::Shared, id: ConnId, out: &mut Outbox, ents: &mut super::entities::Entities) {
    let Some(s) = sessions.get_mut(&id) else { return };
    // 切られた人（/kick など）は Closed になっている。保存（save_data）と同じく InGame と Closed
    if s.state != State::InGame && s.state != State::Closed {
        return;
    }
    let rest = s.return_ui_items(shared);
    if rest.is_empty() {
        return;
    }
    let (pos, dim) = (s.position, s.dim);
    let _dim = super::dim::enter(dim);
    for st in rest {
        eprintln!("{}: 持ち物に入らない分を足もとへ落とす（{} ×{}）", sessions[&id].identity.display_name, shared.tables.name(st.id), st.count);
        ents.spawn_item(shared, sessions, out, st, [pos[0], pos[1] - 1.3, pos[2]], [0.0, 0.1, 0.0], 40);
    }
}

/// 本体の入れ替え・止める前に、全員の開いている画面を閉じる: 入れ物は書き出して閉じ（blocks::close_all_open）、
/// 持ち物・取引・モブの持ち物の画面にも閉じる合図を送り、手の中の物を持ち物へ戻す（バニラは止めるとき入っている人を切り、
/// 切られた人の入れ物は閉じられ、カーソルの物は持ち物に戻る）。送るものは out に入る（呼んだ側が送る）
pub fn close_screens_all(sessions: &mut HashMap<ConnId, Session>, shared: &super::session::Shared, out: &mut Outbox, ents: &mut super::entities::Entities) {
    super::blocks::close_all_open(sessions, shared, out);
    let ids: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&id, _)| id).collect();
    for id in ids {
        if let Some(s) = sessions.get_mut(&id) {
            close_own_screens(s, id, out);
        }
        return_ui_items(sessions, shared, id, out, ents);
    }
}

/// ブロックでない画面（取引・モブの持ち物・自分の持ち物）を、こちらから閉じる
pub(crate) fn close_own_screens(s: &mut Session, id: ConnId, out: &mut Outbox) {
    if let Some(t) = s.trading.take() {
        s.closing_sent(t.window);
        out.push(id, pk::container_close(t.window, 0, true));
    }
    super::mobs::ride::end_entity_screen(s, id, out, true);
    if s.inv_opened {
        s.inv_opened = false;
        s.closing_sent(0);
        out.push(id, pk::container_close(0, 0xff, true));
    }
}

/// 抜けた人を全員から消す。
pub fn left(sessions: &HashMap<ConnId, Session>, gone: &Session, out: &mut Outbox) {
    // 切られた人（/kick・二重ログイン・パケットの上限・読めないまとめ）は閉じる前に State::Closed になっている。
    // 前は InGame の人だけを消していて、切られた人は体も一覧の項目もほかの人の画面に残っていた
    // （入り直すと一覧の Add が無視され、前の項目のまま。12/14 bot で確認）。入ったことのある人（announced）は消す
    if gone.state != State::InGame && !gone.announced {
        return;
    }
    let rm = pk::remove_actor(gone.runtime_id as i64);
    let rl = pk::player_list_remove(&[gone.uuid]);
    // 同じ uuid の人がもう入り直している（落ちてすぐ入り直した二重ログイン。前の接続は 500ms 遅れて閉じる）:
    // 前の接続の「一覧から外す」が新しい接続の項目まで消し、AddPlayer 済みの体がスティーブになっていた（12/14 Earth）。
    // 外したあと、新しい接続の項目（肌つき）を入れ直す。一覧に載ったままの Add は統合版が無視するので、外してから入れる
    let twin = sessions.values().find(|o| o.uuid == gone.uuid && o.state == State::InGame && o.announced);
    let readd = twin.map(|t| (pk::player_list_add(&[list_entry(t)]), pk::player_skin(t.uuid, &t.skin)));
    let msg = pk::text_translate("§e%multiplayer.player.left", &[gone.identity.display_name.as_str()]);
    if twin.is_some() {
        eprintln!("二重ログイン: {} の前の接続を一覧から外し、今の接続を入れ直す", gone.identity.display_name);
    }
    for (&other, o) in sessions.iter() {
        if o.state == State::InGame {
            if let Some(b) = &gone.block_seat {
                // ブロックに乗っていた人の見えない座席も消す
                out.push(other, pk::remove_actor(b.ent as i64));
            }
            out.push(other, rm.clone());
            out.push(other, rl.clone());
            if let Some((add, skin)) = &readd {
                out.push(other, add.clone());
                if !crate::java::is_java(other) {
                    out.push(other, skin.clone());
                }
            }
            out.push(other, msg.clone());
        }
    }
}

/// 変えてよいか（権限・ゲームモード・届く距離・拒否/許可ブロック）。
pub(crate) fn may_edit(me: &Session, shared: &super::session::Shared, p: [i32; 3]) -> bool {
    may_edit_as(me, shared, p, false)
}

/// 足場の柱のてっぺんに積む: 届く距離は使った所 near で見て、置く先 p は遠くてもよい（BDS 1.26.70.3: 高さ 24 の柱の下で使っても、てっぺんに積む）
pub(crate) fn may_stack(me: &Session, shared: &super::session::Shared, near: [i32; 3], p: [i32; 3]) -> bool {
    may_edit(me, shared, near) && !denied(me, shared, p)
}

/// may_edit と同じ。adventure なら、アドベンチャーモードも通す（壊す・置くの許可を別に確かめた所から）
fn may_edit_as(me: &Session, shared: &super::session::Shared, p: [i32; 3], adventure: bool) -> bool {
    let d2: f32 = (0..3).map(|i| (p[i] as f32 + 0.5 - me.position[i]).powi(2)).sum();
    me.permission != crate::config::Permission::Visitor && (matches!(me.game_mode, 0 | 1) || (adventure && me.game_mode == 2)) && d2 <= 14.0 * 14.0 && (me.game_mode == 1 || me.health > 0.0) && !denied(me, shared, p)
}

/// アドベンチャーモードで壊してよいか: 手に持つ物の CanDestroy（can_destroy・ItemStack.setCanDestroy）にそのブロックがある
/// （wiki Adventure mode「can only break blocks if the tool has the can_destroy component」。BDS と同じく名前で見る。
/// 名前空間の無い書き方は minecraft: として読む）。12/20 まで may_edit がアドベンチャーを断っていて、
/// ダンジョンでマナ採掘ツルハシ（CanDestroy にマナ鉱石）で掘っても、クライアントだけ壊れてサーバーで戻されていた
pub(crate) fn adventure_may_break(me: &Session, shared: &super::session::Shared, p: [i32; 3], old: u32) -> bool {
    if me.game_mode != 2 {
        return false;
    }
    let Some(name) = shared.blocks.by_hash(old).map(|b| b.name.as_str()) else { return false };
    let Some(crate::proto::nbt::Value::List(_, l)) = me.inv.held().and_then(|h| h.nbt.as_ref()).and_then(|n| n.get("CanDestroy")) else { return false };
    let listed = l.iter().any(|v| matches!(v, crate::proto::nbt::Value::String(x) if can_destroy_matches(x, name)));
    listed && may_edit_as(me, shared, p, true)
}

/// アドベンチャーモードで置いてよいか: 手の物の CanPlaceOn（can_place_on・ItemStack.setCanPlaceOn）に、
/// クリックしたブロック clicked がある（wiki Adventure mode「can place blocks only on blocks listed in can_place_on」。
/// 名前の比べ方は CanDestroy と同じ）。p は置く先（距離・拒否ブロックを見る）
pub(crate) fn adventure_may_place(me: &Session, shared: &super::session::Shared, p: [i32; 3], clicked: u32, held: &crate::game::items::Stack) -> bool {
    if me.game_mode != 2 {
        return false;
    }
    let Some(name) = shared.blocks.by_hash(clicked).map(|b| b.name.as_str()) else { return false };
    let Some(crate::proto::nbt::Value::List(_, l)) = held.nbt.as_ref().and_then(|n| n.get("CanPlaceOn")) else { return false };
    let listed = l.iter().any(|v| matches!(v, crate::proto::nbt::Value::String(x) if can_destroy_matches(x, name)));
    listed && may_edit_as(me, shared, p, true)
}

/// CanDestroy の 1 つがブロックの名前に合うか。名前空間の無い書き方（"stone"）は、名前空間を除いた名前で比べる
/// （アドオンの getCanDestroy が独自ブロックを名前空間なしで返すことがある。block-permissions.ts）
fn can_destroy_matches(entry: &str, block: &str) -> bool {
    let e = entry.trim();
    if e.contains(':') { e == block } else { block.split_once(':').map_or(block, |x| x.1) == e }
}

/// ボーダーのある柱（world/border.rs）は、どの高さでも、サバイバル・アドベンチャーの人には壊せない・置けない。
/// レバーに触る・骨粉をまくのはよいので、may_edit には入れず、壊す・置くの所だけで見る（BDS 1.26.70.3・12/25 par/bp/KaroBord1・2）
pub(crate) fn border_shut(me: &Session, shared: &super::session::Shared, p: [i32; 3]) -> bool {
    matches!(me.game_mode, 0 | 2) && shared.world().is_some_and(|w| crate::world::border::at(w, &shared.blocks, shared.fallback_block, p[0], p[2]))
}

/// 拒否ブロック（deny）の上の列か。下へ見て、先に見つかったのが deny なら不可・allow なら可（BDS と同じ）。
/// オペレーターのクリエイティブは対象外。
fn denied(me: &Session, shared: &super::session::Shared, p: [i32; 3]) -> bool {
    if me.game_mode == 1 && me.permission == crate::config::Permission::Operator {
        return false;
    }
    let Some(w) = shared.world() else { return false };
    let (Some(deny), Some(allow)) = (shared.blocks.default_of("minecraft:deny").map(|b| b.network_hash), shared.blocks.default_of("minecraft:allow").map(|b| b.network_hash)) else { return false };
    let mut y = p[1];
    while y >= crate::world::terrain_gen::y_cur().0 {
        let r = w.block_at([p[0], y, p[2]], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        if r == deny {
            if std::env::var_os("KARO_DEBUG").is_some() {
                eprintln!("拒否: y={y} r={r} deny={deny} allow={allow} fallback={} air={} name={:?}", shared.fallback_block, shared.air, shared.blocks.by_hash(r).map(|b| &b.name));
            }
            return true;
        }
        if r == allow {
            return false;
        }
        y -= 1;
    }
    false
}

/// 置くブロックにプレイヤーが重なるか（当たり判定のあるブロックだけ）。
pub(crate) fn player_inside(sessions: &HashMap<ConnId, Session>, p: [i32; 3], rid: u32, shared: &super::session::Shared) -> bool {
    player_inside_at(sessions, p, rid, shared, None)
}

/// 同じ。clicker = (置いた人, クリックしたときの目の位置)。置いた人は、今の位置とクリックしたときの位置の両方で重なるときだけ重なるとみる。
/// 12/14 Earth: ジャンプブリッジ（跳びながら足元の先へ置く）で、まとめて届いた入力のあとの位置（もう前へ進んだ・着地した）で調べて
/// 断り、そのあとの設置も「空気への設置」で続けて断っていた（推測。BDS は入力ごとに、その時の位置で置く）。
/// 触れているだけ（足がちょうど上の面）は重ならない（0.01 の余裕。立っているブロックの横へ置くと、足の高さの誤差で断っていた）
pub(crate) fn player_inside_at(sessions: &HashMap<ConnId, Session>, p: [i32; 3], rid: u32, shared: &super::session::Shared, clicker: Option<(ConnId, Option<[f32; 3]>)>) -> bool {
    const E: f32 = 0.01;
    let boxes = shared.tables.boxes(rid, shared.air);
    let hits = |eye: [f32; 3]| {
        let (x, y, z) = (eye[0], eye[1] - 1.62, eye[2]);
        boxes.iter().any(|b| {
            let (bx0, by0, bz0) = (p[0] as f32 + b[0], p[1] as f32 + b[1], p[2] as f32 + b[2]);
            let (bx1, by1, bz1) = (p[0] as f32 + b[3], p[1] as f32 + b[4], p[2] as f32 + b[5]);
            x + 0.3 - E > bx0 && x - 0.3 + E < bx1 && y + 1.8 - E > by0 && y + E < by1 && z + 0.3 - E > bz0 && z - 0.3 + E < bz1
        })
    };
    sessions.iter().filter(|(_, s)| s.state == State::InGame && s.game_mode != 6).any(|(cid, s)| {
        if !hits(s.position) {
            return false;
        }
        match clicker {
            Some((me, Some(at))) if me == *cid && super::anticheat::dist3(at, s.position) < 3.0 => hits(at),
            _ => true,
        }
    })
}

/// 掘った手の道具の耐久を減らす（NBT の Damage）。壊れたら消す。
/// BDS 1.26.70.3 で測った（tools/use-cmp/dur/cases-wear.txt）: 道具 1・剣 2（クモの巣 5 個で 10）・硬さ 0 のブロック（たいまつ）は減らない・
/// 耐久エンチャントは 1/(段+1) の確からしさ（III で石 30 個 → 9）・独自アイテム（durability と digger だけの物）は掘っても減らない
pub(crate) fn wear_held(me: &mut Session, shared: &super::session::Shared, out: &mut Outbox, id: ConnId, hardness: f32) {
    if hardness <= 0.0 {
        return;
    }
    let slot = me.inv.held_slot as usize;
    let Some(h) = me.inv.main[slot].clone() else { return };
    let Some(info) = shared.tables.info(h.id) else { return };
    let Some((kind, _)) = &info.tool else { return };
    if info.durability <= 0 {
        return;
    }
    let n = if kind == "sword" { 2 } else { 1 };
    let next = super::survival::damage_stack(h, n, info.durability);
    me.inv.set(inv::Inv::Main, slot, next);
    let sl = me.inv.main[slot].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
}

/// 持っている物の道具の種類と段（掘れるか・ドロップの判定）。バニラの道具は表のとおり。
/// 行動パックの独自の道具（minecraft:digger だけで minecraft:tags の無い物。MakeCountry のオリハルコンのツルハシなど）は、
/// destroy_speeds がこのブロックに合えば「正しい道具」（段は最上）。種類は合った条件のタグ（is_pickaxe_item_destructible → pickaxe）、
/// 名前で挙げてあるだけならブロックが求める種類。12/13 Earth「オリハルコンのツールで掘ると落ちない」（前は種類なし＝素手扱いで、
/// ツルハシの要る石・鉱石が何も落とさなかった）
pub(crate) fn held_tool(shared: &super::session::Shared, held: Option<&super::items::Stack>, block: u32) -> Option<(String, u8)> {
    let t = &shared.tables;
    let h = held?;
    if let Some(tool) = t.info(h.id).and_then(|i| i.tool.clone()) {
        return Some(tool);
    }
    let x = crate::game::bp::item::get(t.name(h.id))?;
    let kind = crate::game::bp::item::dig_tool(x, super::blocks::state::name(&shared.blocks, block))?;
    let kind = if kind.is_empty() {
        let p = t.blocks.get(&block)?;
        p.harvest.iter().map(|(k, _)| k.clone()).find(|k| k != "hand").or_else(|| p.effective.first().cloned())?
    } else {
        kind
    };
    Some((kind, u8::MAX))
}

/// ハサミ・剣の、ブロックごとの掘る速さ（バニラの道具の段の速さを使わない物）。合わなければ None（ほかの決まりで数える）
fn shear_sword_speed(item: &str, tool: Option<&str>, block: &str) -> Option<f32> {
    let b = block.strip_prefix("minecraft:").unwrap_or(block);
    if item == "minecraft:shears" {
        return Some(if b == "web" || b.ends_with("leaves") || b.ends_with("leaves_flowered") {
            15.0
        } else if b.ends_with("wool") {
            5.0
        } else if b == "vine" || b == "glow_lichen" {
            2.0
        } else {
            1.0
        });
    }
    if tool == Some("sword") {
        return Some(if b == "web" { 15.0 } else { 1.5 });
    }
    None
}

/// 壊れるまでの tick（硬さ・道具・効率・採掘速度上昇/低下）
pub(crate) fn break_ticks(me: &Session, shared: &super::session::Shared, block: u32) -> f32 {
    let t = &shared.tables;
    let Some(p) = t.blocks.get(&block) else { return 0.0 };
    // 硬さ −1（岩盤・バリア・destructible_by_mining: false の独自ブロック）はサバイバルでは壊れない
    // （前は 0 と同じ「すぐ壊れる」扱いで、壊したと言ってくれば通していた）
    if p.hardness < 0.0 {
        // 火・魂の火は表の硬さが -1 でも、叩けばすぐ消える（BDS 1.26.70.3）
        if matches!(shared.blocks.by_hash(block).map(|b| b.name.as_str()), Some("minecraft:fire" | "minecraft:soul_fire")) {
            return 0.0;
        }
        return f32::INFINITY;
    }
    if p.hardness == 0.0 {
        return 0.0;
    }
    let held = me.inv.held();
    let tool = held_tool(shared, held, block);
    let effective = tool.as_ref().is_some_and(|(k, _)| p.effective.iter().any(|e| e == k));
    // ツタは素手では落ちないが、壊す時間は素手でも 1.5 倍（BDS 1.26.70.3 で素手 3 tick で壊れる。×5 にすると 30 tick 要るとして断っていた）
    let can_harvest = p.harvest.iter().any(|(k, lv)| k == "hand" || tool.as_ref().is_some_and(|(tk, tier)| tk == k && tier >= lv))
        || (!p.harvest.is_empty() && p.harvest.iter().all(|(k, _)| k == "shears"));
    let mut speed = 1.0f32;
    // 行動パックのアイテムの digger（destroy_speeds。use_efficiency なら効率も足す）
    let dig = held.and_then(|h| crate::game::bp::item::get(t.name(h.id))).and_then(|x| {
        let s = crate::game::bp::item::dig_speed(x, super::blocks::state::name(&shared.blocks, block))?;
        Some((s, x.dig_eff))
    });
    // 独自ブロックの item_specific_speeds（持っているアイテムの名前か道具の種類が合えば、その速さ。効率も足す）
    let special = if p.item_speeds.is_empty() {
        None
    } else {
        let name = held.map(|h| t.name(h.id)).unwrap_or("");
        p.item_speeds.iter().find(|(k, _)| k == name || tool.as_ref().is_some_and(|(tk, _)| k.strip_prefix('#').is_some_and(|x| x == tk || x == "tool"))).map(|x| x.1)
    };
    if let Some((sp, eff_on)) = dig.filter(|_| special.is_none()) {
        speed = sp.max(0.0001);
        let eff = held.map(super::survival::enchantments).unwrap_or_default().iter().find(|e| e.0 == 15).map(|e| e.1).unwrap_or(0);
        if eff_on && eff > 0 {
            speed += (eff * eff + 1) as f32;
        }
    } else if let Some(sp) = special {
        speed = sp.max(0.0001);
        let eff = held.map(super::survival::enchantments).unwrap_or_default().iter().find(|e| e.0 == 15).map(|e| e.1).unwrap_or(0);
        if eff > 0 {
            speed += (eff * eff + 1) as f32;
        }
    } else if let Some(sp) = held.and_then(|h| shear_sword_speed(t.name(h.id), tool.as_ref().map(|x| x.0.as_str()), super::blocks::state::name(&shared.blocks, block))) {
        // ハサミ・剣は段の速さ（ハサミは段 1 = 木と同じ 2）ではなく、ブロックごとの速さ（葉・クモの巣 15・羊毛 5 など）。
        // 前は葉をハサミで 1 tick で壊すとクライアントは壊し終わるのに、ここで 3 tick 要るとして「速すぎる破壊」で断り、
        // 葉が戻っていた（12/14 報告「ハサミで葉を壊すと表示だけ消える」）
        speed = sp;
        let eff = held.map(super::survival::enchantments).unwrap_or_default().iter().find(|e| e.0 == 15).map(|e| e.1).unwrap_or(0);
        if eff > 0 && sp > 1.0 {
            speed += (eff * eff + 1) as f32;
        }
    } else if effective {
        // 金と銅は掘れる段が木・石と同じでも速さは別（BDS 1.26.70.3: 石を金のツルハシで 7 tick・銅で 12・鉄で 11・石で 15。
        // 速さは 12 と 5。前は 2 と 4 で数えていた）
        let id = held.map(|h| t.name(h.id).trim_start_matches("minecraft:")).unwrap_or("");
        speed = match tool.as_ref().map(|x| x.1).unwrap_or(0) {
            _ if id.starts_with("golden_") => 12.0,
            _ if id.starts_with("copper_") => 5.0,
            1 => 2.0,
            2 => 4.0,
            3 => 6.0,
            4 => 8.0,
            5 => 9.0,
            6 => 12.0,
            _ => 1.0,
        };
        let eff = held.map(super::survival::enchantments).unwrap_or_default().iter().find(|e| e.0 == 15).map(|e| e.1).unwrap_or(0);
        if eff > 0 {
            speed += (eff * eff + 1) as f32;
        }
    }
    let fx = &me.body.effects;
    // 海の力は採掘速度上昇と同じに効く（強いほう）
    let haste = fx.level(super::effects::HASTE).max(fx.level(super::effects::CONDUIT_POWER));
    if haste > 0 {
        speed *= 1.0 + 0.2 * haste as f32;
    }
    let fatigue = fx.level(super::effects::MINING_FATIGUE);
    if fatigue > 0 {
        speed *= 0.3f32.powi(fatigue.min(4));
    }
    let per = if can_harvest { 1.5 } else { 5.0 };
    (p.hardness * per * 20.0 / speed).max(1.0)
}

/// 出来事 1 つの時間を、名前ごとに足す（drop のときに）
struct CostGuard {
    t: std::time::Instant,
    name: &'static str,
    cost: *mut Vec<(&'static str, f32, u32)>,
}

impl Drop for CostGuard {
    fn drop(&mut self) {
        let ms = self.t.elapsed().as_secs_f32() * 1000.0;
        // SAFETY: process の中だけで使い、cost はその間ずっと生きている
        let cost = unsafe { &mut *self.cost };
        match cost.iter_mut().find(|c| c.0 == self.name) {
            Some(c) => {
                c.1 += ms;
                c.2 += 1;
            }
            None => cost.push((self.name, ms, 1)),
        }
    }
}

/// id（runtime id rid・次元 dim）に AddPlayer を送ったので、同じ次元の人の「見えている人」（near_players）に rid を入れる。
/// 本人の一覧は、見えている同じ次元の人を全部にする（入った・次元を移ったときに全員を送ってある）。
/// 前は次の reshow_entering が「新しく入ってきた」と見て、消して AddPlayer をもう一度送っていた（AddPlayer が 2 回。12/9）
fn mark_shown_to_dim(sessions: &mut HashMap<ConnId, Session>, id: ConnId, rid: u64, dim: i32) {
    let mut mine: Vec<u64> = vec![];
    for (&other, o) in sessions.iter_mut() {
        if other == id || o.state != State::InGame || o.dim != dim {
            continue;
        }
        mine.push(o.runtime_id);
        if let Some(v) = o.near_players.as_mut() {
            if let Err(k) = v.binary_search(&rid) {
                v.insert(k, rid);
            }
        }
    }
    if let Some(me) = sessions.get_mut(&id) {
        if me.near_players.is_some() {
            mine.sort_unstable();
            me.near_players = Some(mine);
        }
    }
}

/// 見える範囲の外から入ってきたプレイヤーを出し直す（消して AddPlayer・持ち物・姿）。
/// 統合版のクライアントは読み込んでいないチャンクの人を消すので、遠くから歩いて戻った・tp してきた人が見えないままだった
fn reshow_entering(sessions: &mut HashMap<ConnId, Session>, shared: &super::session::Shared, out: &mut Outbox) {
    // 12/7: 前は見る人ごとに HashSet（SipHash）を作り直していて、100 人で本体スレッドの約 6%（5 tick ごとに 人数² 回の insert）。
    // 見えている人の runtime id を並べた Vec（前の回の物を使い回す）にして、並べた同士を突き合わせる
    let mut players: Vec<(ConnId, u64, i32, i32, i32)> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && s.announced)
        .map(|(&i, s)| (i, s.runtime_id, s.dim, (s.position[0].floor() as i32) >> 4, (s.position[2].floor() as i32) >> 4))
        .collect();
    // runtime id の順に 1 回だけ並べる（絞った now も同じ順になるので、見る人ごとに並べ直さない）
    players.sort_unstable_by_key(|p| p.1);
    let mut enter: Vec<ConnId> = vec![];
    let mut now: Vec<u64> = vec![];
    for &(v, ..) in &players {
        enter.clear();
        let o = sessions.get_mut(&v).unwrap();
        // 前の回の Vec を使い回す（入った直後は None: 数えるだけ。入ったときに全員を送ってある）
        let before = o.near_players.take();
        now.clear();
        now.extend(players.iter().filter(|p| p.0 != v && p.2 == o.dim && o.wants_chunk_in(p.2, p.3, p.4)).map(|p| p.1));
        if let Some(b) = &before {
            // now にあって before に無いもの（どちらも並べてある）
            let mut j = 0;
            for &id in &now {
                while j < b.len() && b[j] < id {
                    j += 1;
                }
                if j >= b.len() || b[j] != id {
                    if let Ok(k) = players.binary_search_by_key(&id, |p| p.1) {
                        enter.push(players[k].0);
                    }
                }
            }
        }
        // before にあって now に無い人（見える範囲から出た）: BDS と同じく RemoveActor で消す（12/14 BDS 1.26.70.3 で確認。
        // tp で遠くへ行くと BDS はすぐ RemoveActor を送り、戻ると AddPlayer）。前は消さず、クライアントがチャンクを捨てるときに
        // 勝手に消していた。そのあと戻ってきた人の出し直しで肌が崩れる・スティーブになると運営から（12/14 Earth。原因の確定はまだ）
        let mut gone: Vec<u64> = vec![];
        // 入った直後（before が None）は、入ったときに同じ次元の全員へ AddPlayer を送ってあるので、同じ次元の全員を前の分とみなす
        let first: Vec<u64>;
        let b_list = match &before {
            Some(b) => Some(b),
            None => {
                first = players.iter().filter(|p| p.0 != v && p.2 == o.dim).map(|p| p.1).collect();
                Some(&first)
            }
        };
        if let Some(b) = b_list {
            let mut j = 0;
            for &id in b {
                while j < now.len() && now[j] < id {
                    j += 1;
                }
                if j >= now.len() || now[j] != id {
                    gone.push(id);
                }
            }
        }
        let mut keep = before.unwrap_or_default();
        std::mem::swap(&mut keep, &mut now);
        o.near_players = Some(keep);
        for rid in gone {
            out.push(v, pk::remove_actor(rid as i64));
        }
        for &id in &enter {
            let me = &sessions[&id];
            // 範囲から出たときに消してあるので、戻ったときは AddPlayer だけ（BDS と同じ並び）
            out.push(v, add_player_pk(me));
            out.push(v, after_add_pk(me));
            if let Some(p) = super::block_seat::for_viewer(me) {
                out.push(v, p);
            }
            if let Some(l) = riding_link_pk(me) {
                out.push(v, l);
            }
            for p in inv::equipment_all(me.runtime_id, &me.inv, &shared.tables) {
                out.push(v, p);
            }
            out.push(v, pk::set_actor_data_player_meta(me.runtime_id, 0, &me.body.meta()));
        }
    }
}

/// 遠くの人へ位置を配る（1 人あたり 1 秒に 1 回・止まっていれば送らない）。見えるところまで来たら毎回の分が届く
fn send_far_moves(sessions: &mut HashMap<ConnId, Session>, tick: u64, out: &mut Outbox) {
    let due: Vec<ConnId> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame && (tick + s.runtime_id) % 20 == 0 && s.far_sent != s.position)
        .map(|(&i, _)| i)
        .collect();
    if due.is_empty() {
        return;
    }
    let view = viewers(sessions);
    for id in due {
        let me = &sessions[&id];
        let p = pk::move_player(me.runtime_id, me.position, me.pitch, me.yaw, me.head_yaw, true, tick);
        let (cx, cz) = ((me.position[0].floor() as i32) >> 4, (me.position[2].floor() as i32) >> 4);
        for v in &view {
            // 四角の外なら持っていない（＝遠い）。四角の中なら今までどおり確かめる
            if v.id != id && v.dim == me.dim && (!v.may_have(me.dim, cx, cz) || sessions.get(&v.id).is_some_and(|o| !o.wants_chunk_in(me.dim, cx, cz))) {
                out.push(v.id, &p);
            }
        }
        let pos = me.position;
        sessions.get_mut(&id).unwrap().far_sent = pos;
    }
}

#[cfg(test)]
mod shear_speed_tests {
    use super::shear_sword_speed;

    #[test]
    fn shears_and_sword() {
        let sh = "minecraft:shears";
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:oak_leaves"), Some(15.0));
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:azalea_leaves_flowered"), Some(15.0));
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:web"), Some(15.0));
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:white_wool"), Some(5.0));
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:vine"), Some(2.0));
        assert_eq!(shear_sword_speed(sh, Some("shears"), "minecraft:dirt"), Some(1.0));
        assert_eq!(shear_sword_speed("minecraft:iron_sword", Some("sword"), "minecraft:web"), Some(15.0));
        assert_eq!(shear_sword_speed("minecraft:iron_pickaxe", Some("pickaxe"), "minecraft:stone"), None);
    }
}

#[cfg(test)]
mod can_destroy_tests {
    use super::can_destroy_matches;

    #[test]
    fn names_match_like_bds() {
        assert!(can_destroy_matches("mc:mana_ore", "mc:mana_ore"));
        assert!(!can_destroy_matches("mc:mana_ore", "mc:arcane_ore"));
        assert!(can_destroy_matches("stone", "minecraft:stone"));
        assert!(can_destroy_matches("minecraft:stone", "minecraft:stone"));
        assert!(can_destroy_matches("mana_ore", "mc:mana_ore"));
        assert!(!can_destroy_matches("mana", "mc:mana_ore"));
    }
}
