//! Java 版のクライアントが直接入れる入口（KARO_JAVA_PORT を設定したときだけ起こす）。
//!
//! - 統合版のパケットを変換しない。Java の人も統合版の人と同じ `Session`（ゲームの状態）として扱い、
//!   入力は `Session` の値と出来事（Event）へ、出力はゲームの状態（位置・持ち物・体・ワールド・モブ・落ちている物）から Java の形で作る。
//! - Java の人の `Session` に積まれた統合版のパケットは送らずに捨てる（メッセージ（Text・CommandOutput）だけは文を取り出して出す）。
//! - 表は data/java/<版>（tools/java-data.py）。
//!
//! 版: Java 版 26.3（protocol 777）。

pub mod chunk;
pub mod codec;
pub mod data;
pub mod net;
pub mod blockent;
pub mod craft;
mod audit;
mod cmds;
mod display;
mod ents;
mod meta;
mod mob_look;
mod fast;
mod comp;
mod form;
pub(crate) mod lang;
mod textc;
pub(crate) mod input;
mod fx;
mod custom;
mod frames;
mod gui;
pub mod maps;
mod ride;
mod shot;
mod station;
mod lectern;
mod fluid_use;
mod cmdblock;
mod structblock;
mod recipe_book;
mod be_look;
mod comp_more;
mod bundle_click;
mod dragon_parts;
mod java_cmd;
mod textfmt;
mod biome_reg;
mod pick;
mod play;
pub mod rpack;
mod skins;
mod addon_light;
mod ent_anim;
mod rig;
mod ent_skin;
mod transfer_probe;
mod boss;
pub(crate) mod proxy;
pub mod xuid;
mod camera;

use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use data::JavaData;
use net::{ToMain, WCmd};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

/// Java の人の接続番号（統合版の接続と重ならないように上の方）
pub const CONN_BASE: ConnId = 1 << 62;

pub fn is_java(id: ConnId) -> bool {
    id >= CONN_BASE
}

/// 紐づけていない Java の人の表示名の頭の印（KARO_JAVA_PREFIX、既定 "."）
pub fn prefix() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| std::env::var("KARO_JAVA_PREFIX").unwrap_or_else(|_| ".".into()))
}

/// Java の人の前の ID（12/20 まで XUID の代わりに使っていた "java-<uuid 16 進>"）。今の XUID は xuid.rs（数字だけ）。
/// 前の ID の保存（players/・スクリプトの記録・権限）は、初めて入ったときに今の XUID へ移す（play.rs）
pub fn java_id(uuid: &[u8; 16]) -> String {
    format!("java-{}", codec::uuid_hex(uuid))
}

/// Java 版の人をほかのサーバーへ移す頼み（transferPlayer・/transfer など。次の poll で Transfer パケットを送る）
static TRANSFERS: std::sync::Mutex<Vec<(ConnId, String, u16)>> = std::sync::Mutex::new(Vec::new());

/// Java 版の人を host:port へ移す（Java 1.20.5+ の Transfer。行き先は Java を受ける番号。KDS なら統合版と同じ番号で受けられる）
pub fn request_transfer(conn: ConnId, host: &str, port: u16) {
    TRANSFERS.lock().unwrap_or_else(|e| e.into_inner()).push((conn, host.to_string(), port));
}

/// この Java の人の移動を中継で扱えるか（この鯖が中継元か、この人が中継されて来た）。名前での移動（/server・port 0）に使う
pub fn can_proxy(conn: ConnId) -> bool {
    proxy::proxy_mode() || (is_java(conn) && proxy::is_forwarded(conn - CONN_BASE))
}

pub(crate) fn registry_packets() -> &'static Vec<Vec<u8>> {
    static R: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    R.get_or_init(|| data::get().registry_packets())
}

pub(crate) fn config_tags_packet() -> &'static Vec<u8> {
    static T: OnceLock<Vec<u8>> = OnceLock::new();
    T.get_or_init(|| data::get().tags_packet("configuration"))
}

type Key = (i32, i32, i32);

/// Java の形のチャンクの使い回し（圧縮済み）。作るのは別スレッド。
pub(crate) struct Chunks {
    pub cache: HashMap<Key, Arc<Vec<u8>>>,
    pending: HashSet<Key>,
    req: Sender<Key>,
    res: Receiver<(Key, Arc<Vec<u8>>, u64)>,
    /// 作り始めたときの番号（作っている間に変わったら捨てる）
    epoch: Arc<Mutex<HashMap<Key, u64>>>,
    pub built: u64,
    pub build_us: u64,
}

const CACHE_CAP: usize = 4096;

impl Chunks {
    fn new(shared: Arc<Shared>, data: &'static JavaData) -> Self {
        let (req, rx) = channel::<Key>();
        let (tx, res) = channel();
        let rx = Arc::new(Mutex::new(rx));
        let epoch: Arc<Mutex<HashMap<Key, u64>>> = Arc::new(Mutex::new(HashMap::new()));
        for _ in 0..2 {
            let (rx, tx, sh, ep, again) = (rx.clone(), tx.clone(), shared.clone(), epoch.clone(), req.clone());
            std::thread::Builder::new()
                .name("java-chunk".into())
                .spawn(move || loop {
                    let Ok(k) = rx.lock().unwrap().recv() else { return };
                    let e = ep.lock().unwrap().get(&k).copied().unwrap_or(0);
                    // 地上のまだ無いチャンクは地形生成に頼み、できたら作り直す（統合版と同じ。12/7 実機: 座標 10 万で地形が無かった）
                    if k.0 == 0 {
                        if let Some(w) = sh.world_in(0) {
                            if !w.has_chunk(crate::world::bedrock::ChunkPos { x: k.1, z: k.2, dim: 0 }, &sh.blocks, sh.fallback_block) {
                                let again = again.clone();
                                let tx2 = tx.clone();
                                if crate::worldgen::server::request(&sh, k.1, k.2, Box::new(move |made| {
                                    if made {
                                        let _ = again.send(k);
                                    } else {
                                        // 取りやめ（だれの近くでもなくなった）: 「頼み中」だけ外す。番号が合わないので写しには入らない
                                        let _ = tx2.send((k, Arc::new(vec![]), u64::MAX));
                                    }
                                })) {
                                    continue;
                                }
                            }
                        }
                    }
                    let t = std::time::Instant::now();
                    let body = chunk::build(&sh, data, k.0, k.1, k.2);
                    let packed = net::compress(&body, net::THRESHOLD);
                    let us = t.elapsed().as_micros() as u64;
                    let _ = us;
                    if tx.send((k, Arc::new(packed), e)).is_err() {
                        return;
                    }
                })
                .expect("java-chunk");
        }
        Chunks { cache: HashMap::new(), pending: HashSet::new(), req, res, epoch, built: 0, build_us: 0 }
    }
    /// あれば返す。無ければ作るよう頼む。
    fn get(&mut self, k: Key) -> Option<Arc<Vec<u8>>> {
        if let Some(c) = self.cache.get(&k) {
            return Some(c.clone());
        }
        if self.pending.insert(k) {
            let _ = self.req.send(k);
        }
        None
    }
    fn invalidate(&mut self, k: Key) {
        self.cache.remove(&k);
        *self.epoch.lock().unwrap().entry(k).or_insert(0) += 1;
    }
    fn drain(&mut self) {
        let ep = self.epoch.lock().unwrap().clone();
        while let Ok((k, c, e)) = self.res.try_recv() {
            self.pending.remove(&k);
            self.built += 1;
            if ep.get(&k).copied().unwrap_or(0) != e {
                continue; // 作っている間に変わった（次に頼み直す）
            }
            if self.cache.len() >= CACHE_CAP {
                self.cache.clear();
            }
            self.cache.insert(k, c);
        }
    }
}

/// Java の人が使う大きい表（翻訳・パックの割り当て・独自エンティティの形と骨・レシピ）を、名乗りを受けたときに別のスレッドで読む（1 回だけ）。
/// 前は入ったあとの本体の tick で読んでいて、最初の人のときに全員が約 0.7 秒止まった（12/24 Earth: 翻訳 0.14 秒・骨 0.37 秒ほか）。
/// 本体の起動のときに読まないのは、Java の人が来ない鯖でメモリを使わないため
fn warmer(shared: &Arc<Shared>, data: &'static JavaData) -> Box<dyn Fn() + Send + Sync> {
    let shared = shared.clone();
    let once = std::sync::Once::new();
    Box::new(move || {
        once.call_once(|| {
            let sh = shared.clone();
            let _ = std::thread::Builder::new().name("java-warm".into()).spawn(move || {
                let t = std::time::Instant::now();
                lang::warm(&sh);
                let _ = rpack::map(data);
                ents::warm();
                let _ = rig::rig("");
                let _ = station::cuts(data, &sh);
                let _ = craft::book(&sh.tables);
                let _ = craft::tag_items(data, "");
                eprintln!("java: Java の人が使う表を読んだ（{:?}）", t.elapsed());
            });
        });
    })
}

pub struct JavaServer {
    rx: Receiver<ToMain>,
    pub(crate) data: &'static JavaData,
    pub(crate) players: HashMap<ConnId, play::JP>,
    /// 読み替えの状態（fx.rs）
    fx: HashMap<ConnId, fx::Fx>,
    /// configuration を済ませて、まだ入れていない人（本体の tick で入れる）
    joining: Vec<Box<net::Joined>>,
    /// スクリプトの beforeEvents.asyncPlayerJoin が決めるのを待っている人（統合版の join_gate と同じ。番号は入ったときの runtime id）
    gated: Vec<(u64, Box<net::Joined>)>,
    pub(crate) chunks: Chunks,
    status: Arc<net::Status>,
    /// 次元ごとのワールドの変化の番号（source.rs の edits_since）
    seq: [Option<u64>; 3],
    started: std::time::Instant,
    /// 計測（1 tick の Java の処理の μ秒の合計と回数）
    pub cost_us: u64,
    pub cost_n: u64,
    report_tick: u64,
}

impl JavaServer {
    /// Java の口を決めて起こす。どれも無ければ None（何も起こさない）。
    /// - KARO_JAVA_PORT=<番号>: その番号（前からの書き方。いちばん強い）
    /// - server.properties の java-port=<番号>
    /// - server.properties の java-enabled=true（番号を書かなければ server-port と同じ）
    ///
    /// `bedrock_tcp` は統合版の TCP（/v1/join）を自分で持っている番号（入口を通すときは None）。Java の番号がそれと同じなら、
    /// 別に待ち受けずに同じ口で受ける（Geyser と同じ。最初のバイトで /v1/join と Java の handshake・RP の HTTP を見分ける）。
    /// 入口（karo-gate）を通すときは、入口が同じ番号で受けて KARO_GATE_JAVA の本体の口へ回す（本体は KARO_JAVA_PORT で別の番号を持つ）
    pub fn start(shared: &Arc<Shared>, bedrock_tcp: Option<u16>) -> Option<JavaServer> {
        let props = &shared.config.props;
        let prop = |k: &str| props.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let enabled = prop("java-enabled").map(|v| v.eq_ignore_ascii_case("true") || v == "1");
        let server_port: Option<u16> = prop("server-port").and_then(|v| v.parse().ok());
        let port: u16 = match std::env::var("KARO_JAVA_PORT").ok().and_then(|p| p.parse::<u16>().ok()) {
            Some(p) => Some(p),
            None if enabled == Some(false) => None,
            None => match prop("java-port").and_then(|v| v.parse::<u16>().ok()) {
                Some(p) => Some(p),
                None if enabled == Some(true) => bedrock_tcp.or(server_port),
                None => None,
            },
        }
        .filter(|&p| p != 0)?;
        if bedrock_tcp.is_none() && Some(port) == server_port {
            eprintln!("java: 入口（karo-gate）を通しているので、Java の口 {port} は入口が持つ。本体は KARO_JAVA_PORT で別の番号（例 127.0.0.1 だけに開けた番号）を持ち、入口に KARO_GATE_JAVA=127.0.0.1:<その番号> を渡す。Java は起こさない");
            return None;
        }
        let shared_port = bedrock_tcp == Some(port);
        let data = data::init(&shared.blocks, &|h| shared.tables.blocks.get(&h).map(|p| p.light).unwrap_or(0));
        custom::init(shared);
        if std::env::var("KARO_JAVA_AUDIT").is_ok_and(|v| v == "1") {
            audit::run(shared, data);
        }
        let online_mode = std::env::var("KARO_JAVA_OFFLINE").map(|v| v != "1").unwrap_or(true);
        let status = Arc::new(net::Status {
            online: std::sync::atomic::AtomicUsize::new(0),
            max: shared.config.max_players,
            motd: shared.config.props.get("server-name").cloned().unwrap_or_else(|| "KaroServer".into()),
            online_mode,
        });
        let (tx, rx) = channel();
        proxy::set_to_main(tx.clone());
        if proxy::backend_mode() {
            eprintln!("java: 中継の行き先として動く（KARO_JAVA_BACKEND=1。中継元の名乗りの無い接続は入れない）");
        }
        if proxy::proxy_mode() {
            eprintln!("java: 中継元として動く（KARO_JAVA_PROXY）");
        }
        let ctx = Arc::new(net::Ctx { data, status: status.clone(), to_main: tx, next_id: std::sync::atomic::AtomicU64::new(0), warm: warmer(shared, data) });
        let _ = registry_packets();
        let _ = config_tags_packet();
        let _ = rpack::get();
        let listened = if shared_port {
            let c = ctx.clone();
            if crate::nethernet::http::set_foreign(Box::new(move |s| net::accept(s, &c))) {
                Ok(std::net::SocketAddr::from(([0, 0, 0, 0], port)))
            } else {
                Err(std::io::Error::other("同じ番号の受け手はもう決まっている"))
            }
        } else {
            net::listen(port, ctx)
        };
        if shared_port {
            eprintln!("java: 統合版と同じ番号 {port} で Java 版も受ける（TCP の最初のバイトで見分ける。UDP は統合版）");
        }
        match listened {
            Ok(a) => eprintln!("java: Java 版 {}（protocol {}）を TCP {a} で待ち受け中（{}）", data.version, data.protocol, if online_mode { "オンライン: Mojang の認証あり" } else { "オフライン: 認証なし（試験用）" }),
            Err(e) => {
                eprintln!("java: TCP {port} で待てない: {e}");
                return None;
            }
        }
        Some(JavaServer { rx, data, players: HashMap::new(), fx: HashMap::new(), joining: vec![], gated: vec![], chunks: Chunks::new(shared.clone(), data), status, seq: [None; 3], started: std::time::Instant::now(), cost_us: 0, cost_n: 0, report_tick: 0 })
    }

    /// 届いたもの（入った・パケット・切れた）を扱う。players::process より前に呼ぶ（入力を出来事にするため）。
    pub fn poll(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut crate::game::entities::Entities, rng: &mut crate::game::items::Rng, tick: u64) {
        let t = std::time::Instant::now();
        for (conn, host, port) in std::mem::take(&mut *TRANSFERS.lock().unwrap_or_else(|e| e.into_inner())) {
            if let Some(jp) = self.players.get(&conn) {
                let name = sessions.get(&conn).map(|s| s.identity.display_name.clone()).unwrap_or_default();
                let say = |m: &str| {
                    let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_SYSTEM_CHAT"));
                    w.text(m).bool(false);
                    let _ = jp.tx.send(WCmd::Pkt(w.finish()));
                };
                // 中継されて来た人（この鯖は中継の行き先）: 移動は中継元（ロビーの KDS）に頼む（proxy.rs）
                if jp.forwarded {
                    eprintln!("java: {name} の移動 {host}:{port} を中継元へ頼む（karo:transfer）");
                    let _ = jp.tx.send(WCmd::Pkt(proxy::transfer_packet(self.data, &host, port)));
                    continue;
                }
                match proxy::resolve(&host, port) {
                    Some(proxy::Target::Local) => say("§eもうこのサーバーにいます"),
                    Some(proxy::Target::Backend(n, a)) => {
                        eprintln!("java: {name} を {n}（{a}）へ中継で移す");
                        if let Err(e) = proxy::begin(conn - CONN_BASE, n, a) {
                            say(&format!("§c{e}"));
                        }
                    }
                    None if port == 0 => say("§cJava 版では、このサーバー移動は使えません"),
                    None => {
                        eprintln!("java: {name} を {host}:{port} へ移す（Transfer）");
                        let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_TRANSFER"));
                        w.string(&host);
                        w.varint(port as i32);
                        let _ = jp.tx.send(WCmd::Pkt(w.finish()));
                    }
                }
            }
        }
        while let Ok(m) = self.rx.try_recv() {
            match m {
                ToMain::Ready(j) => self.joining.push(j),
                ToMain::Packet(id, p) => {
                    let conn = CONN_BASE + id;
                    if let (Some(jp), Some(s)) = (self.players.get_mut(&conn), sessions.get_mut(&conn)) {
                        let _dim = crate::game::dim::enter(s.dim);
                        let ev0 = s.events.len();
                        if let Err(e) = play::handle(jp, s, shared, self.data, &p) {
                            let hex: String = if std::env::var("KARO_JAVA_DEBUG").is_ok_and(|v| v == "1") { p.iter().take(64).map(|b| format!("{b:02x}")).collect() } else { String::new() };
                            eprintln!("java: {} のパケット（番号 {}・{} バイト）を読めない: {e} {hex}", s.identity.display_name, p.first().copied().unwrap_or(0), p.len());
                        }
                        // MOVE_VEHICLE（ride.rs）の位置・向きは Java の決め方。乗り物の種類を見て統合版の決め方に戻す（ents::vehicle_from_java）
                        for ev in s.events.iter_mut().skip(ev0) {
                            if let crate::game::session::Event::VehicleMove(v, pos, yaw) = ev {
                                (*pos, *yaw) = ents::vehicle_from_java(ents, *v, *pos, *yaw);
                            }
                        }
                    }
                    crate::game::mobs::ride::commit_open(ents, sessions, shared, conn, out);
                }
                ToMain::Closed(id, why) => {
                    let conn = CONN_BASE + id;
                    self.joining.retain(|j| j.id != id);
                    self.gated.retain(|(rid, j)| {
                        let keep = j.id != id;
                        if !keep {
                            crate::script::host::admin::join::forget(*rid);
                        }
                        keep
                    });
                    self.leave(sessions, shared, out, ents, rng, conn, tick, true, &why);
                }
                ToMain::Switch(id) => {
                    // 中継の行き先へつながった: この鯖からは抜けたことにして（保存・playerLeave・ほかの人の画面から消す）、切り替える
                    let conn = CONN_BASE + id;
                    if self.players.contains_key(&conn) {
                        self.leave(sessions, shared, out, ents, rng, conn, tick, false, "中継の行き先へ移った");
                        proxy::start_pending(id);
                    } else {
                        proxy::cancel_pending(id);
                    }
                }
                ToMain::SwitchFailed(id, msg) => {
                    if let Some(jp) = self.players.get(&(CONN_BASE + id)) {
                        let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_SYSTEM_CHAT"));
                        w.text(&format!("§c{msg}")).bool(false);
                        let _ = jp.tx.send(WCmd::Pkt(w.finish()));
                    }
                }
            }
        }
        // スクリプトの asyncPlayerJoin（アドオンの入室判定・BAN）を統合版と同じく通す
        for j in std::mem::take(&mut self.joining) {
            // 同じ Java のアカウントがもう入っている（落ちてすぐ入り直し、前の接続がまだ切れていない）: バニラと同じく
            // 前の接続を「別の場所でログイン」で切り、保存してから新しい接続を入れる（前は新しい方を断っていたので、
            // 前の接続が時間切れになる 40 秒ほど入れなかった）。統合版の人と名前が重なるときは今までどおり新しい方を断る
            let xid = play::xuid_for(shared, &j);
            let olds: Vec<ConnId> = sessions.iter().filter(|(c, s)| is_java(**c) && s.identity.xuid == xid).map(|(c, _)| *c).collect();
            for old in olds {
                let jp = self.players.remove(&old);
                self.fx.remove(&old);
                if let Some(jp) = &jp {
                    let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_DISCONNECT"));
                    w.text("別の場所からログインしました");
                    let _ = jp.tx.send(WCmd::Pkt(w.finish()));
                    let _ = jp.tx.send(WCmd::Close);
                }
                crate::script::on_leave(sessions, shared, out, ents, rng, old, tick);
                if let Some(mut s) = sessions.remove(&old) {
                    eprintln!("java: 二重ログイン: {} の前の接続を切る", s.identity.display_name);
                    if let Some(mut jp) = jp {
                        play::return_grid(&mut jp, &mut s, shared);
                    }
                    s.save_data(shared);
                    if s.counted {
                        shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    crate::game::players::left(sessions, &s, out);
                }
            }
            let rid = shared.next_entity_id();
            let display = format!("{}{}", prefix(), j.name);
            if crate::script::host::admin::join::begin(rid, &display, "") {
                self.gated.push((rid, j));
            } else {
                play::join(self, sessions, shared, j, rid);
            }
        }
        for (rid, j) in std::mem::take(&mut self.gated) {
            match crate::script::host::admin::join::take(rid) {
                None => self.gated.push((rid, j)),
                Some(Ok(())) => play::join(self, sessions, shared, j, rid),
                Some(Err(m)) => {
                    let why = textc::form_text(&serde_json::Value::String(m));
                    eprintln!("java: {}{} はスクリプト（asyncPlayerJoin）が断った: {why}", prefix(), j.name);
                    let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_DISCONNECT"));
                    w.text(&why);
                    let _ = j.tx.send(WCmd::Pkt(w.finish()));
                    let _ = j.tx.send(WCmd::Close);
                }
            }
        }
        self.status.online.store(sessions.values().filter(|s| s.state == crate::game::session::State::InGame).count(), std::sync::atomic::Ordering::Relaxed);
        self.cost_us += t.elapsed().as_micros() as u64;
    }

    /// Java の人を抜けさせる（切断・中継の行き先へ移った）。保存・playerLeave・ほかの人の画面から消す。close なら接続も閉じる
    #[allow(clippy::too_many_arguments)]
    fn leave(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut crate::game::entities::Entities, rng: &mut crate::game::items::Rng, conn: ConnId, tick: u64, close: bool, why: &str) {
        let jp = self.players.remove(&conn);
        self.fx.remove(&conn);
        if close {
            if let Some(jp) = &jp {
                let _ = jp.tx.send(WCmd::Close);
            }
        }
        // スクリプトの playerLeave（統合版の切断と同じ。main.rs）。12/9 まで出しておらず、
        // アドオンの人ごとの状態（ロビーのパルクールの計時など）が残り、入り直すと戻され続けた
        crate::script::on_leave(sessions, shared, out, ents, rng, conn, tick);
        if let Some(mut s) = sessions.remove(&conn) {
            eprintln!("java: 切断 {} ({why})", s.identity.display_name);
            // 手の物・クラフトの並びを持ち物へ戻してから保存
            if let Some(mut jp) = jp {
                play::return_grid(&mut jp, &mut s, shared);
            }
            s.save_data(shared);
            if s.counted {
                shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
            crate::game::players::left(sessions, &s, out);
        }
    }

    /// Java の人へ、ゲームの状態から作ったものを送る。統合版のパケットの箱（outbox・s.out）から Java の人の分を取り除く。
    /// main のループで、outbox を各 Session へ配る前に呼ぶ。
    pub fn tick(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &crate::game::entities::Entities, out: &mut Outbox, tick: u64) {
        if self.players.is_empty() {
            // 誰もいなくても、統合版のパケットが溜まらないように
            out.per_conn.retain(|id, _| !is_java(*id));
            self.chunks.drain();
            skins::tick(&mut self.players, sessions, self.data);
            return;
        }
        let t = std::time::Instant::now();
        self.chunks.drain();
        // ワールドの変化 → 使い回しを捨てて、持っている人へブロックを送る
        let mut changed: Vec<(i32, [i32; 3])> = vec![];
        for d in 0..3i32 {
            let Some(w) = shared.world_in(d) else { continue };
            let mut buf = vec![];
            match self.seq[d as usize] {
                None => self.seq[d as usize] = Some(w.edit_seq()),
                Some(s) => match w.edits_since(s, &mut buf) {
                    Some(n) => {
                        self.seq[d as usize] = Some(n);
                        for p in buf {
                            changed.push((d, p));
                        }
                    }
                    None => {
                        // 控えがあふれた: 全部作り直し
                        self.seq[d as usize] = Some(w.edit_seq());
                        self.chunks.cache.retain(|k, _| k.0 != d);
                        for jp in self.players.values_mut() {
                            if jp.dim == d {
                                jp.reload_all();
                            }
                        }
                    }
                },
            }
            if shared.worlds.is_empty() {
                break;
            }
        }
        let mut by_chunk: HashMap<Key, Vec<[i32; 3]>> = HashMap::new();
        for (d, p) in changed {
            by_chunk.entry((d, p[0] >> 4, p[2] >> 4)).or_default().push(p);
        }
        for k in by_chunk.keys() {
            self.chunks.invalidate(*k);
        }
        let ids: Vec<ConnId> = self.players.keys().copied().collect();
        let mut roster = play::Roster::new(sessions);
        ents::add_mob_riders(&mut roster.riders, ents, sessions);
        for id in ids {
            // メッセージ（統合版の Text・CommandOutput）だけ取り出し、残りは捨てる
            let mut pks = out.per_conn.remove(&id).unwrap_or_default();
            if let Some(s) = sessions.get_mut(&id) {
                // 食べ終える・飲み終える（効果などのパケットが s.out に入る）のは取り出す前に。
                // 後だと、その tick の終わりにゲームが s.out を統合版の送り先へ流して捨て、Java に届かない（食べ物・ポーションの効果が出なかった）
                crate::game::survival::java_finish_use(s, shared);
                pks.append(&mut s.out);
            }
            let jp = self.players.get_mut(&id).unwrap();
            let fx = self.fx.entry(id).or_default();
            // スコアボードの持ち主（統合版の unique id → 表示名）
            let name_of = |u: i64| sessions.values().find(|o| o.runtime_id as i64 == u).map(|o| o.identity.display_name.clone());
            // pks は長さ（varint）つきで並べたパケット列（proto::batch::append の形）
            // 翻訳の言語はその人の設定（lang.rs）
            lang::set_locale(shared, sessions.get(&id).map(|s| s.client.language_code.as_str()).unwrap_or(""));
            // 中身の変わったブロックエンティティ（位置・その知らせ）
            let mut be_changed: Vec<([i32; 3], Option<codec::W>)> = vec![];
            let mut i = 0usize;
            while i < pks.len() {
                let (mut n, mut sh) = (0usize, 0u32);
                while i < pks.len() {
                    let b = pks[i];
                    i += 1;
                    n |= ((b & 0x7f) as usize) << sh;
                    sh += 7;
                    if b & 0x80 == 0 || sh > 28 {
                        break;
                    }
                }
                let end = (i + n).min(pks.len());
                if fx::handle(fx, jp, self.data, shared, &pks[i..end]) {
                    i = end;
                    continue;
                }
                if let Some(p) = play::bedrock_message(jp, self.data, &pks[i..end], &name_of) {
                    be_changed.push(p);
                }
                i = end;
            }
            fx::tick(fx, jp, self.data, shared);
            if let Some(s) = sessions.get_mut(&id) {
                play::input_tick(jp, s, shared, id, &ents.mobs, self.data);
            }
            let Some(s) = sessions.get(&id) else { continue };
            // 人の一覧のピング・ゲームモードを 5 秒ごとに送り直す（統合版の PlayerList と同じく変わったら届く）
            if s.tick % 100 == 0 {
                play::refresh_list(jp, self.data, sessions);
            }
            for (p, be) in be_changed {
                self.chunks.invalidate((s.dim, p[0] >> 4, p[2] >> 4));
                if let Some(w) = be_look::block_packet(shared, self.data, s.dim, p, be.is_some()) {
                    jp.send(w);
                }
                if let Some(w) = be {
                    jp.send(w);
                }
            }
            let _dim = crate::game::dim::enter(s.dim);
            // 地形生成へ居場所を知らせる（近くの頼みを先に・だれの近くでもない頼みは捨てる: worldgen/pool.rs）
            crate::worldgen::pool::set_focus(s.runtime_id, jp.dim, jp.center.0, jp.center.1, jp.view);
            play::sync(jp, s, sessions, shared, ents, self.data, &mut self.chunks, &by_chunk, tick, &roster);
            // 持っているチャンクを Session へ写す（変わったときだけ）
            let sig = (jp.loaded.len(), jp.center, jp.dim);
            if jp.mirrored != Some(sig) {
                jp.mirrored = Some(sig);
                if let Some(s) = sessions.get_mut(&id) {
                    s.mirror_java_chunks(jp.loaded.iter(), jp.center, jp.view);
                }
            }
        }
        // 肌の橋渡し（統合版⇔Java。src/java/skins.rs）
        skins::tick(&mut self.players, sessions, self.data);
        out.per_conn.retain(|id, _| !is_java(*id));
        // 閉じた（コマンドで出された）人
        let closed: Vec<ConnId> = self.players.keys().copied().filter(|id| sessions.get(id).is_some_and(|s| s.state == crate::game::session::State::Closed)).collect();
        for id in closed {
            if let Some(jp) = self.players.get(&id) {
                let why = sessions.get(&id).and_then(|s| s.close_reason.clone()).unwrap_or_default();
                jp.disconnect(self.data, &why);
            }
        }
        let us = t.elapsed().as_micros() as u64;
        self.cost_us += us;
        self.cost_n += 1;
        if tick / 1200 != self.report_tick / 1200 && self.cost_n > 0 {
            self.report_tick = tick;
            eprintln!(
                "java: {} 人・1 tick 平均 {:.3}ms（1 人 {:.1}µs）・チャンク作成 {} 個（使い回し {} 個）・起動から {:?}",
                self.players.len(),
                self.cost_us as f64 / self.cost_n as f64 / 1000.0,
                self.cost_us as f64 / self.cost_n as f64 / self.players.len().max(1) as f64,
                self.chunks.built,
                self.chunks.cache.len(),
                self.started.elapsed()
            );
            self.cost_us = 0;
            self.cost_n = 0;
        }
    }

    /// 入れ替え・止めるとき: Java の人には切断を送る（引き継ぎは後の段階。PLAN.md）
    pub fn shutdown(&mut self, msg: &str) {
        for jp in self.players.values() {
            if jp.forwarded {
                // 中継されて来た人（この鯖は中継の行き先）: 切らずに中継元（ロビー）へ戻してもらう（proxy.rs。行き先の名前が空 = 中継元）
                let mut w = codec::W::packet(self.data.pid("play", "clientbound", "CLIENTBOUND_SYSTEM_CHAT"));
                w.text(&format!("§e{msg}")).bool(false);
                let _ = jp.tx.send(WCmd::Pkt(w.finish()));
                let _ = jp.tx.send(WCmd::Pkt(proxy::transfer_packet(self.data, "", 0)));
                let _ = jp.tx.send(WCmd::Close);
                continue;
            }
            jp.disconnect(self.data, msg);
        }
        // 書き出しのスレッドが送り終えるまで少し待つ（このあと exec・終了で接続が閉じる）
        if !self.players.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }

    /// 本体の入れ替え（SIGUSR1・exec）の前: Java の人は入口（karo-gate）が持っていないので引き継げない。
    /// 切断の理由を送り、保存して sessions から外す（入口へ預けないように）。待ち受け口は CLOEXEC なので exec で閉じ、新しい本体が開き直す。
    pub fn before_exec(&mut self, sessions: &mut HashMap<ConnId, Session>, shared: &Shared) {
        let n = self.players.len();
        self.shutdown("サーバーを入れ替えます。少し待って入り直してください");
        for (id, jp) in self.players.iter_mut() {
            if let Some(mut s) = sessions.remove(id) {
                play::return_grid(jp, &mut s, shared);
                s.save_data(shared);
                if s.counted {
                    shared.online.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
        // 統合版の人の画面から消す（新しい本体は Java の人を知らない）
        let gone: Vec<(u64, [u8; 16])> = self.players.values().map(|jp| (jp.rid, jp.uuid)).collect();
        for s in sessions.values_mut() {
            for &(rid, uuid) in &gone {
                s.queue(crate::proto::packets::remove_actor(rid as i64));
                s.queue(crate::proto::packets::player_list_remove(&[uuid]));
            }
        }
        self.players.clear();
        self.fx.clear();
        eprintln!("java: 入れ替えの前に Java の人 {n} 人を切った（保存済み）");
    }
}
