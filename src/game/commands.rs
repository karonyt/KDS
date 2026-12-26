//! コマンド。クライアントへ送る形は BDS 1.26.66 の AvailableCommands から実装済みの分だけ（command_tree.rs）。
//! 返事は BDS と同じ翻訳キーで CommandOutput に入れて返す（クライアントの言語で出る）。
//! 権限: 0（any）はメンバー、1 以上はオペレーター。チート扱い（BDS の flags に 0x80 が無いもの）は allow-cheats が要る。
//!
//! 分け方: ここ（入口・共通・ほとんどのコマンド）、cmd_blocks.rs（setblock/fill/clone/testforblock(s)）、
//! cmd_score.rs（scoreboard）、cmd_execute.rs（execute）、selector.rs（セレクタ）、cmd_parse.rs（区切り・座標）。

use super::cmd_parse::{Args, Coord, CoordKind};
use super::entities::Entities;
use super::items::{Rng, Stack};
use super::players::Outbox;
use super::selector::{self, Target};
use super::session::{Session, Shared, State};
use super::survival::RuleValue;
use crate::config::Permission;
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use crate::proto::packets_cmd::{self as pc, CommandOrigin};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

/// 実装したコマンド（BDS の名前）。ここに無いものはクライアントへ送らない。
/// モブが要るもの（summon・mobevent など）は別の担当が仕組みを作ってから足す。effect・damage は体の仕組み（survival.rs）を使う。
const IMPLEMENTED: &[&str] = &[
    "allowlist", "camerashake", "clear", "clearspawnpoint", "clone", "damage", "daylock", "deop", "difficulty", "effect", "enchant", "execute", "fill", "fog", "function",
    "gamemode", "gamerule", "give", "hud", "kick", "kill", "list", "locate", "me", "music", "op", "particle", "permission", "playsound", "recipe",
    "replaceitem", "save", "say", "schedule", "scoreboard", "setblock", "setmaxplayers", "setworldspawn", "spawnpoint", "spreadplayers", "stop", "summon",
    "stopsound", "tag", "teleport", "tell", "tellraw", "testfor", "testforblock", "testforblocks", "time", "title", "titleraw", "toggledownfall",
    "weather", "xp", "camera", "inputpermission", "playanimation", "transfer", "reloadconfig", "reload", "tickingarea", "structure", "loot", "mobevent", "ride", "event", "changesetting", "scriptevent",
    "aimassist", "controlscheme", "dialogue", "sendshowstoreoffer", "packstack", "serveridentity",
];

pub fn implemented(name: &str) -> bool {
    IMPLEMENTED.contains(&name)
}

/// その人に送るコマンドの形。
pub fn packet(perm: Permission, allow_cheats: bool) -> Vec<u8> {
    super::command_tree::packet_for(level_of(perm), allow_cheats)
}

/// packet から、その人に見せない独自コマンドを除いた形（Session.cmd_hidden）
pub fn packet_hiding(perm: Permission, allow_cheats: bool, hidden: &std::collections::BTreeSet<String>) -> Vec<u8> {
    super::command_tree::packet_hiding(level_of(perm), allow_cheats, hidden)
}

/// 権限 → コマンドの権限の段（ビジターは使えない）。
fn level_of(perm: Permission) -> Option<u8> {
    match perm {
        Permission::Visitor => None,
        Permission::Member => Some(0),
        // BDS のオペレーターは op-permission-level の段（既定 1＝GameDirectors。op・allowlist・reload などは打てない。12/8 BDS 1.26.66 で確かめた）
        Permission::Operator => Some(crate::config::op_level()),
    }
}

// ---- 共通の型 ----

/// コマンドが触るエンティティ（今はプレイヤーと落ちている物）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ent {
    Player(ConnId),
    Item(u64),
    /// モブ（mobs/）
    Mob(u64),
    /// 飛び道具（矢・火の玉・トライデント・投げた物・釣りの浮き。mobs/arrows.rs の ProjView）
    Proj(u64),
}

/// コマンドから見える世界。
pub struct W<'a> {
    pub sessions: &'a mut HashMap<ConnId, Session>,
    pub shared: &'a Shared,
    pub ents: &'a mut Entities,
    pub out: &'a mut Outbox,
    pub rng: &'a mut Rng,
    pub tick: u64,
    /// function・execute の入れ子の深さ
    pub depth: u32,
    /// function で実行した数（functionCommandLimit）
    pub ran: u32,
}

/// 実行の文脈（execute で変わる）。
#[derive(Clone, Debug)]
pub struct Ctx {
    pub executor: Option<Ent>,
    /// 足もとの位置
    pub pos: [f64; 3],
    /// [yaw, pitch]
    pub rot: [f32; 2],
    /// anchored eyes（目の高さは pos に足してある。cmd_execute.rs）
    pub eyes: bool,
    /// 権限の段（0 any 〜 4 owner）
    pub level: u8,
    /// 送り主の名前（say・me の名前）
    pub name: String,
    /// 次元（execute in・at で変わる。src/game/dim.rs）
    pub dim: i32,
}

/// 返事（翻訳キー・成功か・引数）。
#[derive(Default)]
pub struct Out {
    pub msgs: Vec<(String, bool, Vec<String>)>,
    pub success: u32,
    /// sendcommandfeedback が false でも成功の返事を出す（/tps・/ping。見るためのコマンドなので。12/13 Earth で /tps が何も出なかった）
    pub always: bool,
    /// ほかのオペレーターへの「[名前: …]」を出さない（KDS だけのコマンド /tps・/ping・/server）
    pub quiet: bool,
}

impl Out {
    pub fn ok(&mut self, key: &str, p: Vec<String>) {
        self.msgs.push((key.to_string(), true, p));
        self.success += 1;
    }
    pub fn err(&mut self, key: &str, p: Vec<String>) {
        self.msgs.push((key.to_string(), false, p));
    }
    /// 数えるだけ（メッセージなし）
    pub fn count(&mut self) {
        self.success += 1;
    }
}

#[macro_export]
macro_rules! sv {
    ($($x:expr),* $(,)?) => { vec![$($x.to_string()),*] };
}

/// 名前を「, 」でつなぐ。
pub fn join_names(w: &W, es: &[Ent]) -> String {
    es.iter().map(|&e| w.name(e)).collect::<Vec<_>>().join(", ")
}

impl W<'_> {
    pub fn players(&self) -> Vec<ConnId> {
        let mut v: Vec<ConnId> = self.sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&i, _)| i).collect();
        v.sort();
        v
    }
    pub fn feet(&self, e: Ent) -> Option<[f64; 3]> {
        match e {
            Ent::Player(id) => self.sessions.get(&id).filter(|s| s.state == State::InGame).map(|s| [s.position[0] as f64, s.position[1] as f64 - 1.62, s.position[2] as f64]),
            // 物・ボート・トロッコは、中の位置が箱の底より上（通信の位置）。BDS の location・コマンドの位置は箱の底（12/22）
            Ent::Item(r) => self.ents.items.get(&r).map(|i| [i.pos[0] as f64, (i.pos[1] - super::entities::ITEM_HALF) as f64, i.pos[2] as f64]),
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| [m.pos[0] as f64, (m.pos[1] - m.base_off()) as f64, m.pos[2] as f64]),
            Ent::Proj(r) => self.ents.proj(r).map(|p| [p.pos[0] as f64, p.pos[1] as f64, p.pos[2] as f64]),
        }
    }
    /// その物の次元。
    pub fn dim_of(&self, e: Ent) -> i32 {
        match e {
            Ent::Player(id) => self.sessions.get(&id).map(|s| s.dim).unwrap_or(0),
            Ent::Item(r) => self.ents.items.get(&r).map(|i| i.dim).unwrap_or(0),
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| m.dim).unwrap_or(0),
            Ent::Proj(r) => self.ents.proj(r).map(|p| p.dim).unwrap_or(0),
        }
    }
    pub fn rot(&self, e: Ent) -> [f32; 2] {
        match e {
            Ent::Player(id) => self.sessions.get(&id).map(|s| [s.yaw, s.pitch]).unwrap_or_default(),
            Ent::Item(_) => [0.0, 0.0],
            // 矢・トライデント（BDS 1.26.70.3: 北へ投げて刺さったトライデントの getRotation は x −2.4・y −179.6。前はいつも 0）
            Ent::Proj(r) => self.ents.mobs.arrows.get(&r).map(|a| super::mobs::arrows::arrow_rot(a)).map(|[p, y]| [y, p]).unwrap_or_default(),
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| [m.yaw, m.pitch]).unwrap_or_default(),
        }
    }
    pub fn name(&self, e: Ent) -> String {
        match e {
            Ent::Player(id) => self.sessions.get(&id).map(|s| s.identity.display_name.clone()).unwrap_or_default(),
            // 落ちている物は、その物の英語の名前（12/22 BDS 1.26.70.3: "Raw Porkchop"・"Minecart with Chest"）
            Ent::Item(r) => self.ents.items.get(&r).map(|i| item_label(self, self.shared.tables.name(i.stack.id), i.stack.meta)).unwrap_or_else(|| "item".into()),
            // 名札があれば名札、無ければ翻訳キー（クライアントの言語で出る）
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| m.name.clone().unwrap_or_else(|| format!("%entity.{}.name", m.def().id.trim_start_matches("minecraft:")))).unwrap_or_default(),
            Ent::Proj(r) => self.ents.proj(r).map(|p| format!("%entity.{}.name", p.ty.trim_start_matches("minecraft:"))).unwrap_or_default(),
        }
    }
    /// そのチャンクを読み込んでいるか（だれかが持っているチャンクと /tickingarea）。BDS のコマンドは読み込んでいない所のブロックに触れない
    pub fn loaded(&self, dim: i32, cx: i32, cz: i32) -> bool {
        self.shared.ws.ticking_in(dim).contains(&(cx, cz)) || self.sessions.values().any(|s| s.state == State::InGame && s.wants_chunk_in(dim, cx, cz))
    }
    /// 今の次元の箱のチャンクを全部読み込んでいるか
    pub fn loaded_box(&self, min: [i32; 3], max: [i32; 3]) -> bool {
        let d = super::dim::current();
        // 広すぎる箱は、読み込んでいる数を超える（数えずに返す）
        if ((max[0] >> 4) as i64 - (min[0] >> 4) as i64 + 1) * ((max[2] >> 4) as i64 - (min[2] >> 4) as i64 + 1) > 40_000 {
            return false;
        }
        (min[0] >> 4..=max[0] >> 4).all(|x| (min[2] >> 4..=max[2] >> 4).all(|z| self.loaded(d, x, z)))
    }
    /// 体の箱の幅と高さ（セレクタの dx・dy・dz）
    pub fn body_size(&self, e: Ent) -> (f64, f64) {
        let (w, h) = match e {
            Ent::Player(_) => (0.6, 1.8),
            Ent::Item(_) => (0.25, 0.25),
            Ent::Proj(r) => self.ents.proj(r).map(|p| p.body()).unwrap_or((0.25, 0.25)),
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| super::mobs::body_box(m)).unwrap_or((0.6, 1.8)),
        };
        (w as f64, h as f64)
    }
    pub fn type_id(&self, e: Ent) -> &'static str {
        match e {
            Ent::Player(_) => "minecraft:player",
            Ent::Item(_) => "minecraft:item",
            Ent::Mob(r) => self.ents.mobs.list.get(&r).map(|m| m.def().id.as_str()).unwrap_or("minecraft:unknown"),
            Ent::Proj(r) => self.ents.proj(r).map(|p| p.ty).unwrap_or("minecraft:unknown"),
        }
    }
    pub fn tags(&self, e: Ent) -> Vec<String> {
        match e {
            Ent::Player(id) => self.sessions.get(&id).map(|s| s.extra.tags.clone()).unwrap_or_default(),
            Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => self.shared.ws.entity_tags.lock().unwrap().get(&r).cloned().unwrap_or_default(),
        }
    }
    pub fn unique_id(&self, e: Ent) -> i64 {
        match e {
            Ent::Player(id) => self.sessions.get(&id).map(|s| s.runtime_id as i64).unwrap_or(0),
            Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => r as i64,
        }
    }
    pub fn alive(&self, e: Ent) -> bool {
        match e {
            Ent::Player(id) => self.sessions.get(&id).is_some_and(|s| !s.dead),
            Ent::Item(r) => self.ents.items.contains_key(&r),
            Ent::Mob(r) => self.ents.mobs.list.get(&r).is_some_and(|m| m.dead.is_none()),
            Ent::Proj(r) => self.ents.proj(r).is_some(),
        }
    }
    /// スコアボードの参加者の名前（プレイヤーは名前、ほかは "#番号"）。
    pub fn score_key(&self, e: Ent) -> String {
        match e {
            Ent::Player(_) => self.name(e),
            Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => format!("#{r}"),
        }
    }
    /// 動かす（足もとの位置。rot があれば向きも）。行き先の次元は今の次元（src/game/dim.rs。execute in で変わる）。
    pub fn move_to(&mut self, e: Ent, feet: [f64; 3], rot: Option<[f32; 2]>) {
        let d = super::dim::current();
        match e {
            Ent::Player(id) => {
                let shared = self.shared;
                if let Some(s) = self.sessions.get_mut(&id) {
                    if let Some([y, p]) = rot {
                        s.yaw = y;
                        s.head_yaw = y;
                        s.pitch = p.clamp(-90.0, 90.0);
                    }
                    let to = [feet[0] as f32, feet[1] as f32 + 1.62, feet[2] as f32];
                    if s.dim != d && !shared.worlds.is_empty() && crate::java::is_java(id) && super::dim::is_custom(d) {
                        // Java 版は独自の次元へ入れない（第 1 段。PLAN.md「独自の次元」）
                        s.queue(crate::proto::packets::text_raw(&format!("§c{} には Java 版からは入れません", super::dim::name(d))));
                    } else if s.dim != d && !shared.worlds.is_empty() {
                        // 別の次元へ（ChangeDimension）
                        s.change_dimension(shared, d, to, false);
                    } else {
                        s.teleport(to);
                    }
                }
            }
            Ent::Item(r) => {
                if let Some(i) = self.ents.items.get_mut(&r) {
                    if i.dim != d {
                        // 前の次元で出してあった人から消す（新しい次元の人へは、チャンクを持っている人に 10 tick 以内に出す: entities::show_items）
                        i.send_viewers(self.out, &pk::remove_actor(r as i64));
                        i.viewers.clear();
                        i.dim = d;
                    }
                    i.pos = [feet[0] as f32, feet[1] as f32 + super::entities::ITEM_HALF, feet[2] as f32];
                    i.on_ground = false;
                    let p = pc::move_actor_absolute(r, i.pos, 2);
                    i.send_viewers(self.out, &p);
                }
            }
            Ent::Mob(r) => {
                let up = self.ents.mobs.list.get(&r).map_or(0.0, |m| m.base_off());
                super::mobs::teleport(self.ents, r, [feet[0] as f32, feet[1] as f32 + up, feet[2] as f32], rot, self.out)
            }
            Ent::Proj(r) => {
                let to = [feet[0] as f32, feet[1] as f32, feet[2] as f32];
                if !self.ents.mobs.proj_move(r, to, self.out) {
                    self.ents.orbs.teleport(self.sessions, self.out, r, to);
                }
            }
        }
    }
    /// 次元を問わず全員へ（天気・スコアボード・時刻など）
    pub fn broadcast(&mut self, p: &[u8]) {
        self.out.broadcast_all(self.sessions, p, None);
    }
    pub fn send(&mut self, id: ConnId, p: Vec<u8>) {
        self.out.push(id, p);
    }
    /// gamerule sendcommandfeedback
    pub fn feedback(&self) -> bool {
        self.shared.body.gamerules.bool("sendcommandfeedback")
    }
    /// コマンドの相手への知らせ（gameMode.changed・commands.give.successRecipient・commands.tp.successVictim・
    /// commands.always.day.locked など）。BDS は sendcommandfeedback が false なら送らない（12/13 BDS 1.26.70.3 で確かめた）
    pub fn send_feedback(&mut self, id: ConnId, p: Vec<u8>) {
        if self.feedback() {
            self.out.push(id, p);
        }
    }
    pub fn world_time(&self) -> i64 {
        self.shared.time.load(Ordering::Relaxed)
    }
}

/// 座標を文脈で解く（center = 小数点の無い x・z をブロックの真ん中にする）。
pub fn resolve(ctx: &Ctx, c: &[Coord; 3], center: bool) -> [f64; 3] {
    if c[0].kind == CoordKind::Local {
        // ^左 ^上 ^前（Java と同じ式。yaw 0 = 南 +z は統合版も同じ）
        let (yaw, pitch) = (ctx.rot[0] as f64, ctx.rot[1] as f64);
        let r = std::f64::consts::PI / 180.0;
        let (f2, f3) = (((yaw + 90.0) * r).cos(), ((yaw + 90.0) * r).sin());
        let (f4, f5) = ((-pitch * r).cos(), (-pitch * r).sin());
        let (f6, f7) = (((-pitch + 90.0) * r).cos(), ((-pitch + 90.0) * r).sin());
        let fw = [f2 * f4, f5, f3 * f4];
        let up = [f2 * f6, f7, f3 * f6];
        let left = [-(fw[1] * up[2] - fw[2] * up[1]), -(fw[2] * up[0] - fw[0] * up[2]), -(fw[0] * up[1] - fw[1] * up[0])];
        let o = [ctx.pos[0], ctx.pos[1], ctx.pos[2]];
        return [0, 1, 2].map(|i| o[i] + fw[i] * c[2].v + up[i] * c[1].v + left[i] * c[0].v);
    }
    [0, 1, 2].map(|i| match c[i].kind {
        CoordKind::Rel => ctx.pos[i] + c[i].v,
        _ => c[i].v + if center && i != 1 && c[i].int { 0.5 } else { 0.0 },
    })
}

pub fn block_of(p: [f64; 3]) -> [i32; 3] {
    p.map(|v| v.floor() as i32)
}

pub fn fmt_num(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// 構文の誤り。
pub fn syntax(a: &Args, o: &mut Out) {
    o.err("commands.generic.syntax", a.syntax_params());
}

/// セレクタの読みの誤り [前, 語, 後] を、行全体の [前 10 文字, 語, 後 10 文字] に直す（直前に読んだ語がそのセレクタ）
pub fn selector_params(a: &Args, key: &str, p: Vec<String>) -> Vec<String> {
    if key != "commands.generic.syntax" || p.len() != 3 {
        return p;
    }
    let Some(t) = a.toks.get(a.i.wrapping_sub(1)) else { return p };
    let at = t.start + p[0].len();
    let end = at + p[1].len();
    if a.line.get(at..end) != Some(p[1].as_str()) {
        return p;
    }
    vec![super::cmd_parse::syntax_before(&a.line[..at]), p[1].clone(), super::cmd_parse::syntax_after(&a.line[end..])]
}

/// 対象を読む（無ければ default）。合うものが無ければ「合う対象がいない」を返して None。
pub fn targets(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out, default_self: bool) -> Option<Vec<Ent>> {
    let t = match a.peek() {
        Some(_) => {
            let tok = a.next().unwrap();
            match selector::parse(&tok) {
                Ok(t) => t,
                Err((k, p)) => {
                    let p = selector_params(a, k, p);
                    o.err(k, p);
                    return None;
                }
            }
        }
        None if default_self => Target::Sel('s', Default::default()),
        None => {
            syntax(a, o);
            return None;
        }
    };
    let v = selector::select(w, ctx, &t);
    if v.is_empty() {
        o.err("commands.generic.noTargetMatch", vec![]);
        return None;
    }
    Some(v)
}

/// プレイヤーだけの対象。
pub fn player_targets(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out, default_self: bool) -> Option<Vec<ConnId>> {
    // @s（省いたときも）は、送り主が人でなければ「合う対象がいない」。ほかの書き方で人がいなければ targetNotPlayer（12/22 BDS）
    let me = a.peek().is_none_or(|t| t.to_ascii_lowercase().starts_with("@s"));
    let v = targets(w, ctx, a, o, default_self)?;
    if me && !matches!(v[0], Ent::Player(_)) {
        o.err("commands.generic.noTargetMatch", vec![]);
        return None;
    }
    // 人でない物が 1 つでも混じれば何もしない（12/22 BDS: tellraw @e・gamemode creative @e・tell @e・spawnpoint @e）
    let n = v.len();
    let ps: Vec<ConnId> = v.into_iter().filter_map(|e| if let Ent::Player(i) = e { Some(i) } else { None }).collect();
    if ps.len() < n {
        o.err("commands.generic.targetNotPlayer", vec![]);
        return None;
    }
    Some(ps)
}

/// 文の中の @a などを名前に置き換える（say・me・tell）。
pub fn expand_selectors(w: &mut W, ctx: &Ctx, msg: &str) -> String {
    if !msg.contains('@') {
        return msg.to_string();
    }
    let toks = super::cmd_parse::tokenize(msg);
    let mut out = String::new();
    let mut last = 0;
    for t in toks {
        out.push_str(&msg[last..t.start]);
        last = t.end;
        if !t.quoted && t.s.starts_with('@') {
            if let Ok(sel) = selector::parse(&t.s) {
                let v = selector::select(w, ctx, &sel);
                out.push_str(&join_names(w, &v));
                continue;
            }
        }
        out.push_str(&msg[t.start..t.end]);
    }
    out.push_str(&msg[last..]);
    out
}

// ---- 入口 ----

/// プレイヤーが打ったコマンドを実行し、返事を CommandOutput で返す。
#[allow(clippy::too_many_arguments)]
pub fn execute(
    sessions: &mut HashMap<ConnId, Session>,
    shared: &Shared,
    id: ConnId,
    line: &str,
    origin: &CommandOrigin,
    out: &mut Outbox,
    ents: &mut Entities,
    rng: &mut Rng,
    tick: u64,
) {
    let Some(me) = sessions.get(&id) else { return };
    let line = line.trim().trim_start_matches('/');
    eprintln!("command: {} /{line}", me.identity.display_name);
    let ctx = Ctx {
        executor: Some(Ent::Player(id)),
        pos: [me.position[0] as f64, me.position[1] as f64 - 1.62, me.position[2] as f64],
        rot: [me.yaw, me.pitch],
        eyes: false,
        level: level_of(me.permission).unwrap_or(0),
        name: me.identity.display_name.clone(),
        dim: me.dim,
    };
    let visitor = me.permission == Permission::Visitor;
    let mut o = Out::default();
    let mut w = W { sessions, shared, ents, out, rng, tick, depth: 0, ran: 0 };
    let first = line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if visitor {
        o.err("commands.generic.unknown", sv![line.split_whitespace().next().unwrap_or("")]);
    } else if first == "karocmd" {
        // 運営のコマンドの設定（src/game/cmd_perms.rs）。オペレーターだけ（op-permission-level の段に関わらず）
        o.always = true;
        o.quiet = true;
        if w.sessions.get(&id).is_none_or(|s| s.permission != Permission::Operator) {
            o.err("commands.generic.unknown", sv![first]);
        } else {
            let (ok, lines, changed) = super::cmd_perms::karocmd(line[first.len()..].trim());
            for l in lines {
                if ok {
                    o.ok(&l, vec![]);
                } else {
                    o.err(&l, vec![]);
                }
            }
            if changed {
                resend_commands(&mut w);
            }
        }
    } else if super::cmd_perms::is_hidden(&first) {
        // 運営が隠したコマンド: 知らないコマンドと同じ返事（プレイヤーが直接打ったときだけ）
        o.err("commands.generic.unknown", sv![first]);
    } else {
        crate::script::kevents_text::mark("Player");
        run_line(&mut w, &ctx, line, &mut o);
    }
    reply(&mut w, id, origin, o);
}

/// 居る全員へコマンドの形（AvailableCommands）を送り直す（/karocmd で変えたあと）
pub fn resend_commands(w: &mut W) {
    let cheats = super::cmd_extra::cheats(&w.shared.config);
    for id in w.players() {
        if let Some(s) = w.sessions.get_mut(&id) {
            s.send_commands(cheats);
        }
    }
}

/// 返事を送る（12/13 BDS 1.26.70.3 で確かめた形）。
/// - sendcommandfeedback は打ったあとの値で見る（false→true にした /gamerule の返事は出て、true→false は出ない）。
/// - false なら成功の文は出さない（失敗・構文の誤り・権限なし・知らないコマンドは出る）。出す文が無ければ何も送らない。
///   /list・/help・/tell（msg・w）は BDS も false で出す（o.always）。/tps・/ping も出す（運営の指示）。
///   出力の型は true で alloutput、false で silent（BDS と同じ）。
/// - true なら、成功の文を、打った人以外のオペレーターへ「§7§o[名前: 文]」（Text type 10）で知らせる。
fn reply(w: &mut W, id: ConnId, origin: &CommandOrigin, o: Out) {
    let feedback = w.feedback();
    let always = o.always;
    if feedback && !o.quiet {
        notify_operators(w, id, &o.msgs);
    }
    let msgs: Vec<(String, bool, Vec<String>)> = o.msgs.into_iter().filter(|m| feedback || always || !m.1).collect();
    if msgs.is_empty() && o.success > 0 {
        return;
    }
    w.out.push(id, pc::command_output_typed(origin, if feedback { "alloutput" } else { "silent" }, o.success, &msgs));
}

/// BDS の「§7§o[名前: 文]」: 打った人以外の、オペレーターの人へ成功の文を 1 つずつ（12/13 BDS 1.26.70.3 で確かめた。失敗は送らない）
fn notify_operators(w: &mut W, id: ConnId, msgs: &[(String, bool, Vec<String>)]) {
    if !msgs.iter().any(|m| m.1) {
        return;
    }
    let Some(name) = w.sessions.get(&id).map(|s| s.identity.display_name.clone()) else { return };
    let to: Vec<ConnId> = w.players().into_iter().filter(|t| *t != id && w.sessions.get(t).is_some_and(|s| s.permission == Permission::Operator)).collect();
    if to.is_empty() {
        return;
    }
    for m in msgs.iter().filter(|m| m.1) {
        let p = super::command_block::notice_packet(&name, &m.0, &m.2);
        for t in &to {
            w.out.push(*t, p.clone());
        }
    }
}

/// 1 行を実行する（execute・function からも呼ぶ）。
/// /scriptevent の id が「名前空間:名前」で、名前空間が minecraft でないか
fn scriptevent_id_ok(rest: &str) -> bool {
    let id = rest.split_whitespace().next().unwrap_or("");
    matches!(id.split_once(':'), Some((ns, n)) if !ns.is_empty() && !n.is_empty() && ns != "minecraft")
}

pub fn run_line(w: &mut W, ctx: &Ctx, line: &str, o: &mut Out) {
    // karo の commandRun（打つ前に止める・書き換える・打ったあと。src/script/kevents_text.rs）。購読が無ければ見るのはビットだけ
    if crate::script::kevents_text::wants_cmd() {
        return crate::script::kevents_text::command_run(w, ctx, line, o, run_line_plain);
    }
    run_line_plain(w, ctx, line, o);
}

fn run_line_plain(w: &mut W, ctx: &Ctx, line: &str, o: &mut Out) {
    let start = o.msgs.len();
    run_line_inner(w, ctx, line, o);
    not_found_as_syntax(line.trim().trim_start_matches('/'), &mut o.msgs[start..]);
    // モブの名前は英語の文字で返す（mobevent は BDS もキーのまま）
    for m in o.msgs[start..].iter_mut() {
        if !m.0.starts_with("commands.mobevent.") {
            for p in m.2.iter_mut() {
                *p = super::cmd_lang::resolve_entity_keys(p);
            }
        }
    }
}

/// 名前の無いアイテム・効果・エンチャント・ブロックは、BDS では読むときの誤り（commands.generic.syntax で、その語を指す。12/8 BDS で確かめた）
fn not_found_as_syntax(line: &str, msgs: &mut [(String, bool, Vec<String>)]) {
    for m in msgs.iter_mut() {
        if m.1 || !matches!(m.0.as_str(), "commands.give.item.notFound" | "commands.enchant.notFound" | "commands.effect.notFound" | "commands.setblock.notFound") {
            continue;
        }
        let Some(bad) = m.2.first().cloned() else { continue };
        let a = Args::new(line);
        let hit = a.toks.iter().find(|t| t.s == bad).or_else(|| a.toks.iter().find(|t| t.s.trim_start_matches("minecraft:") == bad));
        let Some(t) = hit else { continue };
        m.0 = "commands.generic.syntax".into();
        m.2 = vec![super::cmd_parse::syntax_before(&line[..t.start]), line[t.start..t.end].to_string(), super::cmd_parse::syntax_after(&line[t.end..])];
    }
}

/// 見るためだけのコマンドの形か（/scoreboard の一覧・players test、/tag <対象> list、/time query、
/// /gamerule の値を聞く形、/weather query、/tickingarea list）。
fn is_query_form(name: &str, line: &str) -> bool {
    let t: Vec<String> = line.split_whitespace().skip(1).map(|x| x.to_ascii_lowercase()).collect();
    let at = |i: usize| t.get(i).map(String::as_str).unwrap_or("");
    match name {
        "scoreboard" => matches!((at(0), at(1)), ("objectives", "list") | ("players", "list") | ("players", "test")),
        "tag" => at(1) == "list",
        "time" | "weather" => at(0) == "query",
        "gamerule" => t.len() <= 1,
        "tickingarea" => at(0) == "list",
        _ => false,
    }
}

thread_local! {
    /// 次に読む行は、外側の execute と一緒に形を確かめてある（cmd_execute.rs の run）
    pub static CHECKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn run_line_inner(w: &mut W, ctx: &Ctx, line: &str, o: &mut Out) {
    // その次元のワールドで動かす（src/game/dim.rs）
    let _dim = super::dim::enter(ctx.dim);
    let line = line.trim().trim_start_matches('/');
    let mut a = Args::new(line);
    let Some(word) = a.next() else { return };
    let word = word.to_ascii_lowercase();
    // 運営が段を変えたコマンド（src/game/cmd_perms.rs）は、下の早い道（scriptevent など）より先に段を確かめる
    if let Some(c) = super::command_tree::tree().get(&word).filter(|c| implemented(&c.name)) {
        if super::cmd_perms::level_override(&c.name).is_some_and(|l| l > ctx.level) {
            return o.err("commands.generic.error.permissions", sv![c.name]);
        }
    }
    // BDS に無い、昔からの自前のコマンド
    match word.as_str() {
        "help" | "?" => {
            // BDS は sendcommandfeedback が false でも /help を出す（12/13 BDS 1.26.70.3 で確かめた）
            o.always |= w.depth == 0;
            let list: Vec<&str> = IMPLEMENTED
                .iter()
                .copied()
                .filter(|n| super::command_tree::tree().get(n).is_some_and(|c| super::command_tree::level_of_cmd(c) <= ctx.level && !(w.depth == 0 && super::cmd_perms::is_hidden(&c.name))))
                .collect();
            o.ok(&format!("/{}", list.join(", /")), vec![]);
            return;
        }
        "tps" => {
            o.always = true;
            o.quiet = true;
            let r = super::perf::report();
            let c = |t: f32| if t >= 19.5 { "§a" } else if t >= 15.0 { "§e" } else { "§c" };
            o.ok(&format!("TPS: {}{:.1}§r（5 秒）・{}{:.1}§r（1 分）／1 tick の重さ: 平均 {:.2} ms・最大 {:.2} ms（50 ms まで）", c(r.tps[0]), r.tps[0], c(r.tps[1]), r.tps[1], r.mspt, r.mspt_max), vec![]);
            return;
        }
        "ping" => {
            o.always = true;
            o.quiet = true;
            let Some(Ent::Player(me)) = ctx.executor else { return o.err("commands.generic.noTargetMatch", vec![]) };
            // 運営（gamedirectors 以上）は全員、ほかの人は自分だけ
            let targets: Vec<ConnId> = if ctx.level >= 1 { w.players() } else { vec![me] };
            static NEXT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
            for t in &targets {
                let v = NEXT.fetch_add(1, Ordering::Relaxed) * 1000;
                if let Some(s) = w.sessions.get_mut(t) {
                    s.ping_wait.retain(|x| x.1.elapsed().as_secs() < 30);
                    s.ping_wait.push((v, std::time::Instant::now(), me));
                    w.out.push(*t, super::perf::latency_packet(v));
                }
            }
            o.ok(&format!("ping を測っています（{} 人）", targets.len()), vec![]);
            return;
        }
        // BDS の querytarget（コマンドの一覧には無いがコンソール・スクリプトから打てる。src/console.rs）
        // op-permission-level=2 のオペレーターも権限なし（12/14 BDS 1.26.70.3 で確かめた）
        "querytarget" if ctx.level >= 3 => return crate::console::querytarget(w, ctx, &mut a, o),
        // オペレーター（段 1）は権限なし（12/13 BDS 1.26.70.3 で確かめた）
        "querytarget" if ctx.level >= 1 => return o.err("commands.generic.error.permissions", sv!["querytarget"]),
        // ロード画面なしのサーバー移動（入口 karo-gate が本体を 2 つ以上持つとき。src/game/moving.rs）
        // 「/server」で一覧、「/server <名前>」で自分が移る。だれが打てるかは server.properties の gate-server-command
        "server" if super::moving::command_allowed(w.shared, ctx.level) => {
            o.quiet = true;
            let ja = match ctx.executor {
                Some(Ent::Player(id)) => w.sessions.get(&id).is_none_or(|s| s.client.language_code.starts_with("ja")),
                _ => true,
            };
            let Some(name) = a.next() else {
                let list: Vec<String> = super::moving::cores()
                    .iter()
                    .map(|c| match (c.me, c.up, ja) {
                        (true, _, true) => format!("§a{}§r（ここ）", c.name),
                        (true, _, false) => format!("§a{}§r (here)", c.name),
                        (_, false, true) => format!("§7{}（停止中）§r", c.name),
                        (_, false, false) => format!("§7{} (down)§r", c.name),
                        _ => c.name.clone(),
                    })
                    .collect();
                o.ok(&format!("{}: {}", if ja { "サーバー" } else { "Servers" }, list.join(", ")), vec![]);
                return;
            };
            let Some(Ent::Player(id)) = ctx.executor else {
                return o.err(if ja { "プレイヤーが打つコマンドです（コンソールからは transfer <プレイヤー> <名前>）" } else { "Players only (console: transfer <player> <name>)" }, vec![]);
            };
            let r = w.sessions.get(&id).map(|s| super::moving::try_transfer(s, w.shared, id, &name, 0));
            match r {
                Some(Some(None)) => o.ok(&format!("{} {name}", if ja { "移動します:" } else { "Moving to" }), vec![]),
                Some(Some(Some(msg))) => w.send(id, msg),
                _ => o.err(if ja { "その名前のサーバーはありません（/server で一覧）" } else { "No such server (/server to list)" }, vec![]),
            }
            return;
        }
        // パックが同じ名前の独自コマンド（MakeCountry の makecountry:spawn <国ID>）を登録していれば、そちらへ渡す（12/13 Earth で /spawn が国へ飛ばなかった）
        "spawn" if !crate::script::custom_command_exists("spawn") => {
            if let Some(Ent::Player(id)) = ctx.executor {
                let sp = spawn_of(w, Some(id));
                w.move_to(Ent::Player(id), sp, None);
                o.ok("commands.tp.successVictim", sv![format!("{}, {}, {}", fmt_num(sp[0]), fmt_num(sp[1]), fmt_num(sp[2]))]);
            }
            return;
        }
        // スクリプト（src/script）: /scriptevent と、パックが登録した独自コマンド
        // 名前空間が無い・minecraft: の id は BDS も出さない（成功 0、例外にはしない。12/7 BDS で確認）
        "scriptevent" if !scriptevent_id_ok({ let at = a.i; let r = a.rest().unwrap_or(""); a.i = at; r }) => return o.err("commands.scriptevent.invalidNamespace", vec![]),
        // 返事は BDS と同じ「Script event %%s has been sent」（12/8 BDS で確かめた）。スクリプトが聞いていなくても同じ
        "scriptevent" if { let at = a.i; let r = a.rest().unwrap_or("").to_string(); a.i = at; crate::script::on_scriptevent(w, ctx, &r) } => {
            let id = a.next().unwrap_or_default();
            return o.ok("Script event %%s has been sent", sv![id]);
        }
        _ => {}
    }
    let tree = super::command_tree::tree();
    // 段が足りないコマンドは error.permissions（12/8 BDS で確かめた）
    let lv = super::command_tree::level_of_cmd;
    if let Some(c) = tree.get(&word).filter(|c| implemented(&c.name) && lv(c) > ctx.level) {
        // 引数が要るコマンドを引数なしで打つと、段より先に構文の誤り（transfer。12/8 BDS で確かめた）
        if a.done() && matches!(c.name.as_str(), "transfer") {
            return syntax(&a, o);
        }
        return o.err("commands.generic.error.permissions", sv![c.name]);
    }
    let Some(c) = tree.get(&word).filter(|c| implemented(&c.name) && lv(c) <= ctx.level) else {
        if crate::script::custom_command(w, ctx, &word, a.rest().unwrap_or(""), o).is_some() {
            return;
        }
        // 知らないコマンドは BDS 1.26.70.3 では commands.generic.unknown（その語。12/13 BDS で確かめた。12/8 の 1.26.66 は構文の誤りだった）。
        // execute の中は今も構文の誤り（cmd_execute.rs）
        if w.depth == 0 {
            return o.err("commands.generic.unknown", sv![word]);
        }
        a.i = 0;
        return o.err("commands.generic.syntax", a.syntax_params());
    };
    // スクリプト（runCommand）・コンソールの段 4 はチートの設定に関係なく打てる
    if !super::cmd_extra::cheats(&w.shared.config) && !c.not_cheat() && ctx.level < 4 {
        return o.err("commands.generic.disabled", vec![]);
    }
    if w.depth > 64 {
        return o.err("commands.generic.too.many.requests", vec![]);
    }
    let name = c.name.as_str();
    // 行の全部を先に読む（BDS と同じ。合わなければ何もしない。execute の run の後ろも、外側でまとめて見る。12/22）
    if !CHECKED.with(|c| c.replace(false)) {
        match tree.check(line) {
            Err(at) => return o.err("commands.generic.syntax", super::cmd_syntax::params_at(line, at)),
            // 32 ビットに入らない数
            Ok(Some(n)) => return o.err("commands.generic.num.invalid", sv![n]),
            Ok(None) => {}
        }
    }
    // 見るためだけの形（一覧・問い合わせ）は、sendcommandfeedback が false でも出す（運営の指示 12/13。BDS は出さない）
    if w.depth == 0 && is_query_form(name, line) {
        o.always = true;
    }
    match name {
        // /list・/tell は BDS も sendcommandfeedback が false で出す（12/13 BDS 1.26.70.3 で確かめた。/list は運営の希望でもある）
        "list" => {
            // function の中では付けない（function の返事は commands.function.success だけ）
            o.always |= w.depth == 0;
            list(w, o)
        }
        "me" => me(w, ctx, &mut a, o),
        "say" => say(w, ctx, &mut a, o),
        "tell" => {
            o.always |= w.depth == 0;
            tell(w, ctx, &mut a, o)
        }
        "tellraw" => tellraw(w, ctx, &mut a, o),
        "title" | "titleraw" => title(w, ctx, &mut a, o, name == "titleraw"),
        "gamemode" => gamemode(w, ctx, &mut a, o),
        "teleport" => teleport(w, ctx, &mut a, o),
        "time" => time(w, &mut a, o),
        "daylock" => daylock(w, ctx, &mut a, o),
        "difficulty" => difficulty(w, &mut a, o),
        "op" | "deop" => op(w, ctx, &mut a, o, name == "op"),
        "permission" => permission(w, ctx, &mut a, o),
        "kick" => kick(w, ctx, &mut a, o),
        "allowlist" => allowlist(w, &mut a, o),
        "setmaxplayers" => setmaxplayers(w, &mut a, o),
        "setworldspawn" => setworldspawn(w, ctx, &mut a, o),
        "spawnpoint" | "clearspawnpoint" => spawnpoint(w, ctx, &mut a, o, name == "spawnpoint"),
        "weather" => weather(w, &mut a, o),
        "toggledownfall" => toggledownfall(w, o),
        "gamerule" => gamerule(w, &mut a, o),
        "xp" => xp(w, ctx, &mut a, o),
        "locate" => locate(w, ctx, &mut a, o),
        "stop" => {
            w.shared.ws.stop.store(true, Ordering::SeqCst);
            o.ok("commands.stop.start", vec![]);
        }
        "save" => save(w, &mut a, o),
        "playsound" => playsound(w, ctx, &mut a, o),
        "stopsound" => stopsound(w, ctx, &mut a, o),
        "particle" => particle(w, ctx, &mut a, o),
        "camerashake" => camerashake(w, ctx, &mut a, o),
        "fog" => fog(w, ctx, &mut a, o),
        "hud" => hud(w, ctx, &mut a, o),
        "music" => music(w, ctx, &mut a, o),
        "kill" => kill(w, ctx, &mut a, o),
        "summon" => summon(w, ctx, &mut a, o),
        "effect" => effect(w, ctx, &mut a, o),
        "damage" => damage(w, ctx, &mut a, o),
        "give" => give(w, ctx, &mut a, o),
        "clear" => clear(w, ctx, &mut a, o),
        "enchant" => enchant(w, ctx, &mut a, o),
        "replaceitem" => replaceitem(w, ctx, &mut a, o),
        "spreadplayers" => spreadplayers(w, ctx, &mut a, o),
        "recipe" => recipe(w, ctx, &mut a, o),
        "tag" => tag(w, ctx, &mut a, o),
        "testfor" => {
            if let Some(v) = targets(w, ctx, &mut a, o, false) {
                let n = join_names(w, &v);
                o.ok("commands.testfor.success", sv![n]);
                o.success += v.len() as u32 - 1;
            }
        }
        "function" => function(w, ctx, &mut a, o),
        "schedule" => schedule(w, &mut a, o),
        "setblock" => super::cmd_blocks::setblock(w, ctx, &mut a, o),
        "fill" => super::cmd_blocks::fill(w, ctx, &mut a, o),
        "clone" => super::cmd_blocks::clone(w, ctx, &mut a, o),
        "testforblock" => super::cmd_blocks::testforblock(w, ctx, &mut a, o),
        "testforblocks" => super::cmd_blocks::testforblocks(w, ctx, &mut a, o),
        "scoreboard" => super::cmd_score::scoreboard(w, ctx, &mut a, o),
        "execute" => super::cmd_execute::execute(w, ctx, &mut a, o),
        "camera" => super::cmd_more::camera(w, ctx, &mut a, o),
        "aimassist" => super::cmd_more::aimassist(w, ctx, &mut a, o),
        "dialogue" => super::cmd_dialogue::command(w, ctx, &mut a, o),
        "packstack" => super::cmd_more::packstack(w, &mut a, o),
        // サーバーの身元の鍵（NetherNet の a=identity）を keys/server_identity_key.pem へ（BDS と同じ。12/8）
        "serveridentity" => {
            let at = a.i;
            match a.next().map(|s| s.to_ascii_lowercase()) {
                Some(act) if matches!(act.as_str(), "save" | "delete" | "status") => {
                    let (ok, msg) = crate::nethernet::identity::command(&w.shared.config.root, &act);
                    if ok {
                        o.ok(&msg, vec![]);
                    } else {
                        o.err(&msg, vec![]);
                    }
                }
                Some(_) => {
                    a.i = at;
                    syntax(&mut a, o)
                }
                None => syntax(&mut a, o),
            }
        }
        "sendshowstoreoffer" => super::cmd_more::sendshowstoreoffer(w, ctx, &mut a, o),
        "controlscheme" => super::cmd_more::controlscheme(w, ctx, &mut a, o),
        "inputpermission" => super::cmd_more::inputpermission(w, ctx, &mut a, o),
        "playanimation" => super::cmd_more::playanimation(w, ctx, &mut a, o),
        "transfer" => super::cmd_more::transfer(w, ctx, &mut a, o),
        "reloadconfig" => super::cmd_more::reloadconfig(w, o),
        "reload" => super::cmd_more::reload(w, o),
        "tickingarea" => super::cmd_more::tickingarea(w, ctx, &mut a, o),
        "structure" => super::cmd_more::structure(w, ctx, &mut a, o),
        "loot" => super::cmd_more::loot(w, ctx, &mut a, o),
        "mobevent" => super::cmd_more::mobevent(w, &mut a, o),
        "ride" => super::cmd_extra::ride(w, ctx, &mut a, o),
        "event" => super::cmd_extra::event(w, ctx, &mut a, o),
        "scriptevent" => super::cmd_extra::scriptevent(w, ctx, &mut a, o),
        "changesetting" if a.eat("difficulty") => difficulty(w, &mut a, o),
        "changesetting" => super::cmd_extra::changesetting(w, &mut a, o),
        _ => o.err("commands.generic.notimplemented", vec![]),
    }
}

// ---- 話す ----

fn list(w: &mut W, o: &mut Out) {
    let names: Vec<String> = w.players().iter().map(|i| w.sessions[i].identity.display_name.clone()).collect();
    let max = w.shared.ws.max_players.load(Ordering::Relaxed);
    o.ok("commands.players.list", sv![names.len(), max]);
    o.msgs.push(("commands.players.list.names".into(), true, sv![names.join(", ")]));
}

fn speaker(w: &W, ctx: &Ctx) -> String {
    ctx.executor.map(|e| w.name(e)).unwrap_or_else(|| ctx.name.clone())
}

fn me(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(msg) = a.rest() else { return o.err("commands.generic.invalidMessage", vec![]) };
    let msg = expand_selectors(w, ctx, msg);
    // BDS: Text type 1（chat）・発言者なし・「* 名前 本文」（12/8 BDS で確かめた）
    let p = pc::text_with_source(1, "", &format!("* {} {msg}", speaker(w, ctx)));
    w.broadcast(&p);
    o.count();
}

fn say(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let msg = a.rest().map(|m| expand_selectors(w, ctx, m)).unwrap_or_default();
    // 空の文・だれにも合わないセレクタだけの文（12/22 BDS: say @e[type=cow]）
    if msg.trim().is_empty() {
        return o.err("commands.generic.invalidMessage", vec![]);
    }
    // BDS: Text type 8（announcement）・発言者つき・「[名前] 本文」（12/8 BDS で確かめた）
    let who = speaker(w, ctx);
    let p = pc::text_with_source(8, &who, &format!("[{who}] {msg}"));
    w.broadcast(&p);
    o.count();
}

fn tell(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let Some(msg) = a.rest() else { return o.err("commands.generic.invalidMessage", vec![]) };
    let msg = expand_selectors(w, ctx, msg);
    let from = speaker(w, ctx);
    // BDS: 相手へ Text type 7（whisper・発言者つき）、打った人へは返事 message.display.outgoing。自分あても通る（12/8 BDS で確かめた）
    for t in ts {
        let to = w.name(Ent::Player(t));
        w.send(t, pc::text_with_source(7, &from, &msg));
        o.ok("commands.message.display.outgoing", sv![to, msg]);
    }
}

/// rawtext の JSON を、セレクタとスコアを文字にした JSON にする（翻訳はクライアント）。
pub fn rawtext(w: &mut W, ctx: &Ctx, json: &str, recipient: Option<Ent>) -> Result<String, (&'static str, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| ("commands.generic.json.invalid", sv![e]))?;
    if v.as_object().is_some_and(|m| m.is_empty()) {
        return Err(("commands.tellraw.error.noData", vec![]));
    }
    let mut r = resolve_raw(w, ctx, &v, recipient)?;
    with_as_rawtext(&mut r);
    // 中身が空なら null（12/22 BDS）
    if r["rawtext"].as_array().is_some_and(|x| x.is_empty()) {
        r["rawtext"] = serde_json::Value::Null;
    }
    Ok(r.to_string())
}

fn resolve_raw(w: &mut W, ctx: &Ctx, v: &serde_json::Value, recipient: Option<Ent>) -> Result<serde_json::Value, (&'static str, Vec<String>)> {
    use serde_json::json;
    let Some(arr) = v.get("rawtext").and_then(|r| r.as_array()) else { return Err(("commands.tellraw.error.notArray", vec![])) };
    let mut out = vec![];
    for item in arr {
        let Some(obj) = item.as_object() else { return Err(("commands.tellraw.error.itemIsNotObject", vec![])) };
        if let Some(t) = obj.get("text") {
            let Some(t) = t.as_str() else { return Err(("commands.tellraw.error.textNotString", vec![])) };
            out.push(json!({"text": t}));
        } else if let Some(s) = obj.get("selector") {
            let Some(s) = s.as_str() else { return Err(("commands.tellraw.error.selectorNotString", vec![])) };
            let names = match selector::parse(s) {
                Ok(t) => {
                    let es = selector::select(w, ctx, &t);
                    join_names(w, &es)
                }
                Err(_) => String::new(),
            };
            // だれにも合わないセレクタ・点の無い score は書かない（12/22 BDS）
            if !names.is_empty() {
                out.push(json!({"text": names}));
            }
        } else if let Some(sc) = obj.get("score") {
            let Some(sc) = sc.as_object() else { return Err(("commands.tellraw.error.scoreNotObject", vec![])) };
            let Some(name) = sc.get("name").and_then(|n| n.as_str()) else { return Err(("commands.tellraw.error.scoreNameNotString", vec![])) };
            let Some(obj_name) = sc.get("objective").and_then(|n| n.as_str()) else { return Err(("commands.tellraw.error.scoreObjectiveNotString", vec![])) };
            let keys: Vec<String> = if name == "*" {
                recipient.map(|e| vec![w.score_key(e)]).unwrap_or_default()
            } else if name.starts_with('@') {
                match selector::parse(name) {
                    Ok(t) => selector::select(w, ctx, &t).into_iter().map(|e| w.score_key(e)).collect(),
                    Err(_) => vec![],
                }
            } else {
                vec![name.to_string()]
            };
            let sb = w.shared.ws.scoreboard.lock().unwrap();
            let text = keys.iter().filter_map(|k| sb.objective(obj_name).and_then(|o| o.scores.get(k))).map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
            drop(sb);
            if !text.is_empty() {
                out.push(json!({"text": text}));
            }
        } else if let Some(t) = obj.get("translate") {
            let Some(t) = t.as_str() else { return Err(("commands.tellraw.error.translateNotString", vec![])) };
            let mut e = json!({"translate": t});
            if let Some(with) = obj.get("with") {
                e["with"] = if with.is_array() {
                    with.clone()
                } else if with.is_object() {
                    resolve_raw(w, ctx, with, recipient)?
                } else {
                    return Err(("commands.tellraw.error.withNotArrayOrRawText", vec![]));
                };
            }
            out.push(e);
        } else if obj.contains_key("rawtext") {
            out.push(resolve_raw(w, ctx, item, recipient)?);
        }
    }
    Ok(serde_json::json!({ "rawtext": out }))
}

/// "with": ["a","b"] を BDS と同じ "with": {"rawtext":[{"text":"a"},…]} に直す（12/8 BDS で確かめた）
fn with_as_rawtext(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(serde_json::Value::Array(xs)) = m.get("with") {
                let list: Vec<serde_json::Value> = xs.iter().map(|x| serde_json::json!({ "text": x.as_str().map(|s| s.to_string()).unwrap_or_else(|| x.to_string()) })).collect();
                m.insert("with".into(), serde_json::json!({ "rawtext": list }));
            }
            for (_, x) in m.iter_mut() {
                with_as_rawtext(x);
            }
        }
        serde_json::Value::Array(xs) => xs.iter_mut().for_each(with_as_rawtext),
        _ => {}
    }
}

fn tellraw(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let at = a.i;
    let Some(json) = a.rest() else { return o.err("commands.tellraw.error.noData", vec![]) };
    for t in ts {
        match rawtext(w, ctx, json, Some(Ent::Player(t))) {
            // 読めない JSON は構文の誤り（その JSON 全体を指す。12/8 BDS で確かめた）
            Err(("commands.generic.json.invalid", _)) => {
                // 括弧が閉じていない（途中で終わる）JSON は行の終わりを指す（「Unexpected "": at "aw @a {bad>><<"」。12/8 撮った）
                if serde_json::from_str::<serde_json::Value>(json).err().is_some_and(|e| e.is_eof()) {
                    a.i = a.toks.len();
                    return o.err("commands.generic.syntax", a.syntax_params());
                }
                a.i = at;
                let mut p = a.syntax_params();
                p[1] = json.to_string();
                p[2] = String::new();
                return o.err("commands.generic.syntax", p);
            }
            Ok(j) => {
                // BDS は JSON の末尾に改行を付ける（12/8 BDS で確かめた）
                w.send(t, pc::text_object(9, &format!("{j}\n")));
                o.count();
            }
            Err((k, p)) => return o.err(k, p),
        }
    }
}

fn title(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out, raw: bool) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let Some(mode) = a.next() else { return syntax(a, o) };
    // 返事の引数は相手の名前（12/8 BDS で確かめた）
    let names = join_names(w, &ts.iter().map(|&t| Ent::Player(t)).collect::<Vec<_>>());
    let key = if raw { "commands.titleraw.success" } else { "commands.title.success" };
    let base = match mode.as_str() {
        "clear" => 0,
        "reset" => 1,
        "title" => 2,
        "subtitle" => 3,
        "actionbar" => 4,
        "times" => 5,
        _ => {
            a.i -= 1;
            return syntax(a, o);
        }
    };
    if base == 5 {
        let (Some(i), Some(s), Some(f)) = (a.int(), a.int(), a.int()) else { return syntax(a, o) };
        for t in &ts {
            w.send(*t, pc::set_title(5, "", [i, s, f]));
        }
        return o.ok(key, sv![names]);
    }
    if base <= 1 {
        for t in &ts {
            w.send(*t, pc::set_title(base, "", [0; 3]));
        }
        return o.ok(key, sv![names]);
    }
    // 文が空なら invalidMessage（12/22 BDS。say・me・tell も）
    let Some(text) = a.rest() else { return if raw { syntax(a, o) } else { o.err("commands.generic.invalidMessage", vec![]) } };
    for t in ts {
        let p = if raw {
            match rawtext(w, ctx, text, Some(Ent::Player(t))) {
                Ok(j) => pc::set_title(base + 4, &format!("{j}\n"), [0; 3]),
                Err((k, p)) => return o.err(k, p),
            }
        } else {
            pc::set_title(base, text, [0; 3])
        };
        w.send(t, p);
    }
    o.ok(key, sv![names]);
}

// ---- プレイヤーの状態 ----

fn gamemode_of(s: &str) -> Option<i32> {
    Some(match s.to_ascii_lowercase().as_str() {
        "survival" | "s" | "0" => 0,
        "creative" | "c" | "1" => 1,
        "adventure" | "a" | "2" => 2,
        "default" | "d" | "5" => 5,
        "spectator" | "6" => 6,
        _ => return None,
    })
}

fn gamemode_label(m: i32) -> &'static str {
    match m {
        0 => "%createWorldScreen.gameMode.survival",
        1 => "%createWorldScreen.gameMode.creative",
        2 => "%createWorldScreen.gameMode.adventure",
        _ => "%createWorldScreen.gameMode.spectator",
    }
}

fn gamemode(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(m) = a.next() else { return syntax(a, o) };
    // 知らないモードは構文の誤り（12/8 BDS で確かめた）
    let Some(mut mode) = gamemode_of(&m) else {
        if m.parse::<i32>().is_ok() {
            return o.err("commands.gamemode.fail.invalid", sv![m]);
        }
        a.i -= 1;
        return syntax(a, o);
    };
    let default = mode == 5;
    if default {
        mode = w.shared.config.gamemode;
    }
    let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
    for t in ts {
        let s = w.sessions.get_mut(&t).unwrap();
        s.set_game_mode(mode);
        let n = s.identity.display_name.clone();
        // 本人にも、ほかの人にも gameMode.changed を送る（BDS は自分あてでも送る。12/8 BDS で確かめた）
        // default は「サーバーの既定」と書く（12/8 BDS で確かめた）
        let label = if default { "%createWorldScreen.gameMode.serverDefault" } else { gamemode_label(mode) };
        w.send_feedback(t, victim_text("gameMode.changed", &[label]));
        if ctx.executor == Some(Ent::Player(t)) {
            o.ok("commands.gamemode.success.self", sv![label]);
        } else {
            o.ok("commands.gamemode.success.other", sv![label, n]);
        }
    }
}

/// 立てる場所か（足と頭に当たり判定が無い）。
fn clear_at(w: &W, feet: [f64; 3]) -> bool {
    let Some(world) = w.shared.world() else { return true };
    let b = block_of(feet);
    (0..2).all(|dy| {
        let h = world.block_at([b[0], b[1] + dy, b[2]], &w.shared.blocks, w.shared.air, w.shared.fallback_block).unwrap_or(w.shared.air);
        w.shared.tables.boxes(h, w.shared.air).is_empty()
    })
}

/// from から to を向く [yaw, pitch]。
pub fn facing(from: [f64; 3], to: [f64; 3]) -> [f32; 2] {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let h = (dx * dx + dz * dz).sqrt();
    [(-dx).atan2(dz).to_degrees() as f32, (-dy.atan2(h)).to_degrees() as f32]
}

/// tp の座標は小数 2 桁（BDS と同じ。12/8 BDS で確かめた）
fn f2(v: f64) -> String {
    format!("{v:.2}")
}

fn teleport(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // 1) tp <座標> ... 2) tp <対象> <座標> ... 3) tp <相手> 4) tp <対象> <相手>
    let mut victims: Vec<Ent>;
    let mut dest_pos: Option<[f64; 3]> = None;
    let mut dest_ent: Option<Ent> = None;
    if a.peek().is_some_and(|t| super::cmd_parse::split_coords(t).is_some()) {
        // 数で始まれば座標（人の名前とは読まない。12/22 BDS: tp 0 100 は構文の誤り）
        let Some(p) = a.pos() else {
            a.i = a.toks.len();
            return syntax(a, o);
        };
        let Some(e) = ctx.executor else { return o.err("commands.generic.invalidcontext", vec![]) };
        victims = vec![e];
        dest_pos = Some(resolve(ctx, &p, true));
    } else {
        let Some(first) = targets(w, ctx, a, o, false) else { return };
        if let Some(p) = a.pos() {
            victims = first;
            dest_pos = Some(resolve(ctx, &p, true));
        } else if a.peek().is_some() && a.peek() != Some("true") && a.peek() != Some("false") {
            victims = first;
            let Some(d) = targets(w, ctx, a, o, false) else { return };
            if d.len() != 1 {
                return o.err("commands.generic.tooManyTargets", vec![]);
            }
            dest_ent = Some(d[0]);
        } else {
            if first.len() != 1 {
                return o.err("commands.generic.tooManyTargets", vec![]);
            }
            let Some(e) = ctx.executor else { return o.err("commands.generic.invalidcontext", vec![]) };
            dest_ent = Some(first[0]);
            victims = vec![e];
        }
    }
    // 向き: facing <座標|相手> か yRot xRot
    let mut rot: Option<[f32; 2]> = None;
    let mut face: Option<[f64; 3]> = None;
    if dest_pos.is_some() {
        if a.eat("facing") {
            if let Some(p) = a.pos() {
                face = Some(resolve(ctx, &p, false));
            } else {
                let Some(t) = targets(w, ctx, a, o, false) else { return };
                face = w.feet(t[0]).map(|p| [p[0], p[1] + 1.62, p[2]]);
            }
        } else if let Some(y) = a.rot() {
            let yaw = if y.kind == CoordKind::Rel { ctx.rot[0] + y.v as f32 } else { y.v as f32 };
            let pitch = match a.rot() {
                Some(x) if x.kind == CoordKind::Rel => ctx.rot[1] + x.v as f32,
                Some(x) => x.v as f32,
                None => ctx.rot[1],
            };
            rot = Some([yaw, pitch]);
        }
    }
    let check = a.boolean().unwrap_or(false);
    let _force = a.boolean();
    if !a.done() {
        return syntax(a, o);
    }
    victims.dedup();
    // 座標へ送ったとき、BDS 1.26.70.3 は返事を 1 通にまとめて名前を並べる（12/12 tp @e[type=pig] ~ ~1 ~ で確かめた。行き先は全員同じ）
    // 相手へ送ったときも同じで、成功数は送った数 + 1（12/22 BDS: tp @e[type=armor_stand] @s → [A, B Alice]・3）
    let mut ent_ok: Vec<String> = Vec::new();
    let mut coord_ok: Vec<String> = Vec::new();
    let mut coord_to = [0.0f64; 3];
    for v in victims {
        let to = match (dest_pos, dest_ent) {
            // BDS は ±30000000 に収める（12/8 BDS で確かめた）
            (Some(p), _) => p.map(|v| v.clamp(-30_000_000.0, 30_000_000.0)),
            (None, Some(e)) => match w.feet(e) {
                Some(p) => p,
                None => continue,
            },
            _ => continue,
        };
        let r = match (face, dest_ent) {
            (Some(f), _) => Some(facing([to[0], to[1] + 1.62, to[2]], f)),
            (None, Some(e)) if dest_pos.is_none() => Some(w.rot(e)),
            _ => rot,
        };
        let vn = w.name(v);
        if check && !clear_at(w, to) {
            o.err("commands.tp.safeTeleportFail", sv![vn, format!("{}, {}, {}", f2(to[0]), f2(to[1]), f2(to[2]))]);
            continue;
        }
        // 相手へ送るときは相手の次元へ（BDS は別の次元の相手へも次元ごと移す。12/14 運営の報告: 座標だけ移って次元が変わらなかった）
        let _dim = dest_ent.filter(|_| dest_pos.is_none()).map(|e| super::dim::enter(w.dim_of(e)));
        w.move_to(v, to, r);
        drop(_dim);
        match dest_ent {
            Some(e) if dest_pos.is_none() => {
                let dn = w.name(e);
                if let Ent::Player(id) = v {
                    w.send_feedback(id, victim_text("commands.tp.successVictim", &[&dn]));
                }
                ent_ok.push(vn);
            }
            _ => {
                if let Ent::Player(id) = v {
                    w.send_feedback(id, victim_text("commands.tp.successVictim", &[&format!("{}, {}, {}", f2(to[0]), f2(to[1]), f2(to[2]))]));
                }
                coord_ok.push(vn);
                coord_to = to;
            }
        }
    }
    if let (false, Some(e)) = (ent_ok.is_empty(), dest_ent) {
        let dn = w.name(e);
        o.ok("commands.tp.success", sv![ent_ok.join(", "), dn]);
        o.success += ent_ok.len() as u32;
    }
    if !coord_ok.is_empty() {
        let n = coord_ok.len() as u32;
        o.ok("commands.tp.success.coordinates", sv![coord_ok.join(", "), f2(coord_to[0]), f2(coord_to[1]), f2(coord_to[2])]);
        o.success += n - 1;
    }
}

fn set_time(w: &mut W, t: i64) {
    w.shared.time.store(t, Ordering::Relaxed);
    let p = pk::set_time(t as i32);
    w.broadcast(&p);
}

fn time_marker(s: &str) -> Option<i64> {
    Some(match s {
        "day" => 1000,
        "noon" => 6000,
        "sunset" => 12000,
        "night" => 13000,
        "midnight" => 18000,
        "sunrise" => 23000,
        _ => return None,
    })
}

fn time(w: &mut W, a: &mut Args, o: &mut Out) {
    let now = w.world_time();
    match a.next().as_deref() {
        Some("add") => {
            let Some(n) = a.int() else { return syntax(a, o) };
            set_time(w, now + n as i64);
            // BDS 1.26 は時計の文（時計の名前と新しい時刻。12/8 BDS で確かめた）
            o.ok("commands.time.clock.added", sv![n, "minecraft:overworld", now + n as i64]);
        }
        Some("set") => {
            let day = now.div_euclid(24000) * 24000;
            if let Some(n) = a.int() {
                if n < 0 {
                    return o.err("commands.time.clock.num.tooSmall", sv![0]);
                }
                set_time(w, n as i64);
                return o.ok("commands.time.clock.set", sv!["minecraft:overworld", n]);
            }
            let Some(m) = a.next() else { return syntax(a, o) };
            // 知らない時刻の名前は BDS 1.26.70.3 では timemarker.failed（12/13 BDS で確かめた）
            let Some(v) = time_marker(&m) else {
                return o.err("commands.time.clock.timemarker.failed", sv![m, "minecraft:overworld"]);
            };
            let cur = now.rem_euclid(24000);
            let t = match a.next().as_deref() {
                Some("previous") => day + v - if v > cur { 24000 } else { 0 },
                Some("stay") => day + v,
                // 既定は次に来るその時刻。今がちょうどその時刻なら動かない（12/22 BDS: 47000 で time set sunrise → 47000）
                _ => day + v + if v < cur { 24000 } else { 0 },
            };
            set_time(w, t);
            o.ok("commands.time.clock.set", sv!["minecraft:overworld", t]);
        }
        Some("query") => match a.next().as_deref() {
            Some("daytime") => o.ok("commands.time.query.daytime", sv![now.rem_euclid(24000)]),
            Some("gametime") => o.ok("commands.time.query.gametime", sv![now]),
            Some("day") => o.ok("commands.time.query.day", sv![now.div_euclid(24000)]),
            Some("time") => o.ok("commands.time.query.gametime", sv![now]),
            _ => syntax(a, o),
        },
        Some(m @ ("pause" | "resume")) => {
            let run = m == "resume";
            set_rule(w, "dodaylightcycle", RuleValue::Bool(run));
            o.ok(if run { "commands.time.clock.resumed" } else { "commands.time.clock.paused" }, sv!["minecraft:overworld", now]);
        }
        Some("of") => o.err("commands.time.clock.failed", sv![a.next().unwrap_or_default()]),
        _ => syntax(a, o),
    }
}

fn daylock(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let lock = a.boolean().unwrap_or(true);
    set_rule(w, "dodaylightcycle", RuleValue::Bool(!lock));
    if lock {
        set_time(w, w.world_time().div_euclid(24000) * 24000 + 6000); // 12/22 BDS 1.26.70.3: 6000（wiki は 5000）
    }
    // BDS は返事を出さず、打った人へ知らせ（Text type 10）だけ送る（12/8 BDS で確かめた）
    let key = if lock { "commands.always.day.locked" } else { "commands.always.day.unlocked" };
    match ctx.executor {
        Some(Ent::Player(id)) => {
            w.send_feedback(id, victim_text(key, &[]));
            o.count();
        }
        _ => o.ok(key, vec![]),
    }
}

fn difficulty(w: &mut W, a: &mut Args, o: &mut Out) {
    let Some(s) = a.next() else { return syntax(a, o) };
    let Some(d) = crate::config::difficulty_from(&s) else {
        // 範囲の外の数は parameter.invalid（12/22 BDS）
        if s.parse::<i32>().is_ok() {
            return o.err("commands.generic.parameter.invalid", sv![s]);
        }
        a.i -= 1;
        return syntax(a, o);
    };
    w.shared.body.difficulty.store(d, Ordering::Relaxed);
    w.shared.ws.mark_dirty();
    w.shared.ws.mark_dirty();
    let p = pk::set_difficulty(d as u32);
    w.broadcast(&p);
    // BDS は大文字の名前（EASY など。12/8 BDS で確かめた）
    let n = ["PEACEFUL", "EASY", "NORMAL", "HARD"][d.clamp(0, 3) as usize];
    o.ok("commands.difficulty.success", sv![n]);
}

fn op(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out, up: bool) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let p = if up { Permission::Operator } else { Permission::Member };
    for t in ts {
        let s = w.sessions.get_mut(&t).unwrap();
        let n = s.identity.display_name.clone();
        if s.identity.xuid.is_empty() || w.shared.config.set_permission(&s.identity.xuid, p).is_err() {
            o.err(if up { "commands.op.failed" } else { "commands.deop.failed" }, sv![n]);
            continue;
        }
        s.set_permission(p, super::cmd_extra::cheats(&w.shared.config));
        o.ok(if up { "commands.op.success" } else { "commands.deop.success" }, sv![n]);
        w.send_feedback(t, pk::text_translate(if up { "commands.op.message" } else { "commands.deop.message" }, &[]));
    }
}

fn permission(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let cfg = &w.shared.config;
    match a.next().as_deref() {
        Some("list") => {
            let l: Vec<String> = w.players().iter().map(|i| &w.sessions[i]).map(|s| format!("{}: {}", s.identity.display_name, s.permission.name())).collect();
            o.ok(&l.join("\n"), vec![]);
        }
        Some("reload") => {
            if let Err(e) = cfg.reload_lists() {
                return o.err("commands.generic.exception", sv![e]);
            }
            let allow = super::cmd_extra::cheats(cfg);
            for s in w.sessions.values_mut().filter(|s| s.state == State::InGame) {
                let p = cfg.permission_of(&s.identity.xuid);
                if p != s.permission {
                    s.set_permission(p, allow);
                }
            }
            o.ok("commands.permissions.reloaded", vec![]);
        }
        Some("set") => {
            let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
            let Some(p) = a.next().and_then(|s| Permission::parse(&s)) else { return syntax(a, o) };
            for t in ts {
                let s = w.sessions.get_mut(&t).unwrap();
                let n = s.identity.display_name.clone();
                if s.identity.xuid.is_empty() || w.shared.config.set_permission(&s.identity.xuid, p).is_err() {
                    o.err("commands.permissions.save.failed", sv![p.name(), n]);
                    continue;
                }
                s.set_permission(p, super::cmd_extra::cheats(&w.shared.config));
                o.ok("commands.permissions.set.success", sv![p.name(), n]);
            }
        }
        _ => syntax(a, o),
    }
}

fn kick(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // 名前なしは構文の誤り（BDS: 「Unexpected "": at "/kick>><<"」。12/8 撮った）
    let Some(tok) = a.peek().map(|s| s.to_string()) else { return syntax(a, o) };
    // BDS は noTargetMatch のあとに kick.not.found（12/8 BDS で確かめた）
    let Some(ts) = player_targets(w, ctx, a, o, false) else {
        // セレクタの name= があれば、その名前だけを書く（12/22 BDS: kick @a[name=x] → x）
        let who = tok.split_once("name=").map(|(_, r)| r.split([',', ']']).next().unwrap_or("").trim_matches('"').to_string()).filter(|_| tok.starts_with('@')).unwrap_or(tok);
        return o.err("commands.kick.not.found", sv![who]);
    };
    let reason = a.rest().map(|s| s.to_string());
    for t in ts {
        // スクリプトの player.runCommand("kick @s …")（段 4）は BDS で本人を切る（12/8 BDS 1.26.66.1 で確かめた。
        // Earth の読み込み中・認証失敗のキックがこれを使う）。チャットから打った自分は断る
        if ctx.executor == Some(Ent::Player(t)) && ctx.level < 4 {
            o.err("commands.kick.not.yourself", vec![]);
            continue;
        }
        let s = w.sessions.get_mut(&t).unwrap();
        let n = s.identity.display_name.clone();
        let d = s.kick(reason.as_deref().unwrap_or("%disconnectionScreen.disconnected"));
        w.send(t, d);
        match &reason {
            Some(r) => o.ok("commands.kick.success.reason", sv![n, r]),
            None => o.ok("commands.kick.success", sv![n]),
        }
    }
}

fn allowlist(w: &mut W, a: &mut Args, o: &mut Out) {
    let cfg = &w.shared.config;
    match a.next().as_deref() {
        Some(op @ ("add" | "remove")) => {
            let Some(n) = a.next() else { return syntax(a, o) };
            let add = op == "add";
            match cfg.allowlist_set(&n, add) {
                Ok(true) => o.ok(if add { "commands.allowlist.add.success" } else { "commands.allowlist.remove.success" }, sv![n]),
                _ => o.err(if add { "commands.allowlist.add.failed" } else { "commands.allowlist.remove.failed" }, sv![n]),
            }
        }
        Some("list") => {
            let l: Vec<String> = cfg.allowlist.read().unwrap().iter().map(|e| e.name.clone()).collect();
            o.ok("commands.allowlist.list", sv![l.len(), l.len()]);
            o.msgs.push((l.join(", "), true, vec![]));
        }
        Some("reload") => match cfg.reload_lists() {
            Ok(()) => o.ok("commands.allowlist.reloaded", vec![]),
            Err(e) => o.err("commands.generic.exception", sv![e]),
        },
        Some("on" | "off") => o.err("§eallowlist の有効・無効は server.properties の allow-list で切り替えて、サーバーを再起動してください", vec![]),
        _ => syntax(a, o),
    }
}

fn setmaxplayers(w: &mut W, a: &mut Args, o: &mut Out) {
    let Some(n) = a.int() else { return syntax(a, o) };
    let online = w.shared.online.load(Ordering::SeqCst).max(1);
    let v = (n.max(1) as usize).clamp(online, 1000);
    w.shared.ws.max_players.store(v, Ordering::Relaxed);
    o.ok("commands.setmaxplayers.success", sv![v]);
    if v > n.max(1) as usize {
        o.ok("commands.setmaxplayers.success.lowerbound", vec![]);
    } else if v < n as usize {
        o.ok("commands.setmaxplayers.success.upperbound", vec![]);
    }
}

/// その人が生き返る場所（/spawnpoint → /setworldspawn → level.dat の出現地点）。足もとの位置。
pub fn spawn_of(w: &W, id: Option<ConnId>) -> [f64; 3] {
    let extra = id.and_then(|i| w.sessions.get(&i)).map(|s| &s.extra);
    let p = super::world_state::spawn_point(w.shared.spawn, &w.shared.ws, extra);
    [p[0] as f64, p[1] as f64 - 1.62, p[2] as f64]
}

fn setworldspawn(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let p = match a.pos() {
        Some(c) => block_of(resolve(ctx, &c, false)),
        None if a.done() => block_of(ctx.pos),
        None => return syntax(a, o),
    };
    // 高さはワールドの中に収める（12/22 BDS: 500 → 319）
    let (ylo, yhi) = crate::world::terrain_gen::y_cur();
    let p = [p[0], p[1].clamp(ylo, yhi - 1), p[2]];
    *w.shared.ws.world_spawn.lock().unwrap() = Some(p);
    w.shared.ws.mark_dirty();
    let pkt = pk::set_spawn_position(1, p, 0, p);
    w.broadcast(&pkt);
    o.ok("commands.setworldspawn.success", sv![p[0], p[1], p[2]]);
}

fn spawnpoint(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out, set: bool) {
    let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
    let p = if set {
        match a.pos() {
            Some(c) => Some(block_of(resolve(ctx, &c, false))),
            None if a.done() => Some(block_of(ctx.pos)),
            None => return syntax(a, o),
        }
    } else {
        None
    };
    let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
    for &t in &ts {
        let s = w.sessions.get_mut(&t).unwrap();
        s.extra.spawn_point = p;
        s.extra.spawn_dim = if p.is_some() { ctx.dim } else { 0 };
        // ベッド・アンカーの出現地点も消す（/spawnpoint のほうが新しい）
        s.extra.bed = None;
        let sp = p.unwrap_or_else(|| w.shared.ws.world_spawn.lock().unwrap().unwrap_or([w.shared.spawn[0] as i32, (w.shared.spawn[1] - 1.62) as i32, w.shared.spawn[2] as i32]));
        s.queue(pk::set_spawn_position(0, sp, if p.is_some() { ctx.dim } else { 0 }, sp));
    }
    match (p, ts.len()) {
        (Some(p), 1) => o.ok("commands.spawnpoint.success.single", sv![names, p[0], p[1], p[2]]),
        (Some(p), _) => o.ok("commands.spawnpoint.success.multiple.specific", sv![names, p[0], p[1], p[2]]),
        (None, 1) => o.ok("commands.clearspawnpoint.success.single", sv![names]),
        (None, _) => o.ok("commands.clearspawnpoint.success.multiple", sv![names]),
    }
}

// ---- 天気・ゲームルール ----

/// 天気を変えて全員へ送る。
pub fn set_weather(w: &mut W, rain: bool, thunder: bool, duration: i32) {
    let ps = {
        let mut wt = w.shared.ws.weather.lock().unwrap();
        wt.rain = rain;
        wt.thunder = thunder;
        wt.timer = duration;
        wt.packets()
    };
    w.shared.ws.mark_dirty();
    for p in ps {
        w.broadcast(&p);
    }
}

fn weather(w: &mut W, a: &mut Args, o: &mut Out) {
    let Some(t) = a.next() else { return syntax(a, o) };
    if t == "query" {
        let wt = w.shared.ws.weather.lock().unwrap().clone();
        let s = if wt.thunder { "thunder" } else if wt.rain { "rain" } else { "clear" };
        return o.ok("commands.weather.query", sv![format!("%commands.weather.query.{s}")]);
    }
    let dur = match a.int() {
        // 0 はエラーにならない（12/22 BDS）
        Some(0) => 6000 + w.rng.range(0, 12000),
        Some(d) if !ranged(d, 1, 1_000_000, o) => return,
        Some(d) => d,
        None => 6000 + w.rng.range(0, 12000),
    };
    match t.as_str() {
        "clear" => set_weather(w, false, false, dur),
        "rain" => set_weather(w, true, false, dur),
        "thunder" => set_weather(w, true, true, dur),
        _ => {
            a.i -= 1;
            return syntax(a, o);
        }
    }
    o.ok(&format!("commands.weather.{t}"), vec![]);
}

fn toggledownfall(w: &mut W, o: &mut Out) {
    let rain = w.shared.ws.weather.lock().unwrap().rain;
    let d = 6000 + w.rng.range(0, 12000);
    set_weather(w, !rain, false, d);
    o.ok("commands.downfall.success", vec![]);
}

/// ゲームルールを変えて全員へ送る（値の置き場は Shared.body.gamerules）。
pub fn set_rule(w: &mut W, name: &str, v: RuleValue) {
    w.shared.body.gamerules.set(name, v);
    w.shared.ws.mark_dirty();
    // KDS だけのルールはクライアントへ送らない（BDS に無い名前）
    if super::survival::KDS_ONLY_RULES.contains(&name.to_ascii_lowercase().as_str()) {
        return;
    }
    let p = super::world_state::rule_packet(name, v);
    w.broadcast(&p);
}

/// /gamerule の一覧の並び（BDS 1.26.66 の出力のまま）
const GAMERULE_ORDER: &[&str] = &[
    "commandBlockOutput", "doDayLightCycle", "doEntityDrops", "doFireTick", "recipesUnlock", "doLimitedCrafting", "doMobLoot", "doMobSpawning",
    "doTileDrops", "doWeatherCycle", "drowningDamage", "fallDamage", "fireDamage", "keepInventory", "mobGriefing", "pvp", "showCoordinates",
    "playerWaypoints", "locatorbar", "showDaysPlayed", "naturalRegeneration", "tntExplodes", "sendCommandFeedback", "maxCommandChainLength",
    "doInsomnia", "commandBlocksEnabled", "randomTickSpeed", "doImmediateRespawn", "showDeathMessages", "functionCommandLimit", "spawnRadius",
    "showTags", "freezeDamage", "respawnBlocksExplode", "showBorderEffect", "showRecipeMessages", "playersSleepingPercentage",
    "projectilesCanBreakBlocks", "tntExplosionDropDecay",
];

fn gamerule(w: &mut W, a: &mut Args, o: &mut Out) {
    use super::world_state::rule_text;
    let wp = |v: RuleValue| if v == RuleValue::Int(0) { "off".to_string() } else { "everyone".to_string() };
    let Some(name) = a.next() else {
        // BDS の並びと書き方（12/8 BDS 1.26.66 で確かめた）。表に無いものは後ろへ
        let all = w.shared.body.gamerules.all();
        let mut l: Vec<String> = vec![];
        for n in GAMERULE_ORDER {
            if let Some((_, v)) = all.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)) {
                l.push(format!("{n} = {}", if n.eq_ignore_ascii_case("playerwaypoints") { wp(*v) } else { rule_text(*v) }));
            }
        }
        for (k, v) in &all {
            if !GAMERULE_ORDER.iter().any(|n| n.eq_ignore_ascii_case(k)) {
                l.push(format!("{k} = {}", rule_text(*v)));
            }
        }
        return o.ok(&l.join(", "), vec![]);
    };
    let key = name.to_ascii_lowercase();
    let Some(cur) = w.shared.body.gamerules.get(&key) else {
        a.i -= 1;
        return syntax(a, o);
    };
    let waypoints = key == "playerwaypoints";
    let Some(v) = a.next() else {
        let v = if waypoints { wp(cur) } else { rule_text(cur) };
        return o.ok(&format!("{name} = {v}"), vec![]);
    };
    let nv = match (cur, v.as_str()) {
        (_, "everyone") if waypoints => RuleValue::Int(1),
        (_, "off") if waypoints => RuleValue::Int(0),
        _ if waypoints => return o.err("commands.gamerule.playerwaypoints.invalid", vec![]),
        (RuleValue::Bool(_), "true") => RuleValue::Bool(true),
        (RuleValue::Bool(_), "false") => RuleValue::Bool(false),
        (RuleValue::Int(_), s) => match s.parse::<i32>() {
            Ok(i) => {
                // 値の範囲（12/22 BDS）
                let hi = match key.as_str() {
                    "randomtickspeed" => 4096,
                    "functioncommandlimit" => 10_000,
                    "spawnradius" => 128,
                    _ => i32::MAX,
                };
                if matches!(key.as_str(), "randomtickspeed" | "functioncommandlimit" | "spawnradius") && !ranged(i, 0, hi, o) {
                    return;
                }
                RuleValue::Int(i)
            }
            Err(_) => {
                a.i -= 1;
                return syntax(a, o);
            }
        },
        _ => {
            a.i -= 1;
            return syntax(a, o);
        }
    };
    set_rule(w, &key, nv);
    // 名前は打ったとおりに返す（12/8 BDS で確かめた）
    o.ok("commands.gamerule.success", sv![name, v]);
}

fn xp(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(tok) = a.next() else { return syntax(a, o) };
    let (num, levels) = match tok.strip_suffix(['l', 'L']) {
        Some(n) => (n, true),
        None => (tok.as_str(), false),
    };
    // 数だが i32 に入らない（12/22 BDS）
    if num.parse::<i32>().is_err() && num.parse::<f64>().is_ok_and(|v| v.abs() > i32::MAX as f64) && !num.contains(['.', 'e', 'E']) {
        return o.err("commands.generic.num.invalid", sv![num]);
    }
    let Ok(n) = num.parse::<i32>() else {
        a.i -= 1;
        return syntax(a, o);
    };
    if !levels && n < 0 {
        return o.err("commands.xp.failure.widthdrawXp", vec![]);
    }
    let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
    for t in ts {
        let s = w.sessions.get_mut(&t).unwrap();
        // 値の置き場と送るのは survival.rs（Body の経験値）
        if levels {
            s.add_levels(n);
        } else {
            s.add_experience(n);
        }
        let name = s.identity.display_name.clone();
        match (levels, n < 0) {
            (false, _) => o.ok("commands.xp.success", sv![n, name]),
            (true, false) => o.ok("commands.xp.success.levels", sv![n, name]),
            (true, true) => o.ok("commands.xp.success.negative.levels", sv![-n, name]),
        }
    }
}

/// /locate structure の名前 → (返事の名前, 探す構造物)。BDS は 2 通りの名前を受ける（確かめた 1.26.70.3）:
/// 昔の名前（pillageroutpost など。minecraft: を付けると断られる）と、登録名（pillager_outpost など。minecraft: は付けても付けなくてもよい）。
/// 大文字は断られる。地上にあるものだけ（ネザー・エンドの構造物は今は無い）
fn locate_structure_group(name: &str) -> Option<(&'static str, &'static [&'static str])> {
    let (prefixed, bare) = match name.strip_prefix("minecraft:") {
        Some(b) => (true, b),
        None => (false, name),
    };
    // 昔の名前
    let legacy = match bare {
        "pillageroutpost" => Some("pillager_outpost"),
        "ancientcity" => Some("ancient_city"),
        "buriedtreasure" => Some("buried_treasure"),
        "ruinedportal" => Some("ruined_portal"),
        _ => None,
    };
    if legacy.is_some() && prefixed {
        return None;
    }
    let canon = legacy.unwrap_or(bare);
    Some(match canon {
        "village" => ("village", &["minecraft:village_plains", "minecraft:village_desert", "minecraft:village_savanna", "minecraft:village_snowy", "minecraft:village_taiga"][..]),
        "pillager_outpost" => ("pillager_outpost", &["minecraft:pillager_outpost"][..]),
        "mansion" => ("mansion", &["minecraft:mansion"][..]),
        "monument" => ("monument", &["minecraft:monument"][..]),
        "stronghold" => ("stronghold", &["minecraft:stronghold"][..]),
        "ancient_city" => ("ancient_city", &["minecraft:ancient_city"][..]),
        "buried_treasure" => ("buried_treasure", &["minecraft:buried_treasure"][..]),
        "mineshaft" => ("mineshaft", &["minecraft:mineshaft", "minecraft:mineshaft_mesa"][..]),
        "ruined_portal" => ("ruined_portal", &["minecraft:ruined_portal", "minecraft:ruined_portal_desert", "minecraft:ruined_portal_jungle", "minecraft:ruined_portal_swamp", "minecraft:ruined_portal_mountain", "minecraft:ruined_portal_ocean"][..]),
        "shipwreck" => ("shipwreck", &["minecraft:shipwreck", "minecraft:shipwreck_beached"][..]),
        "ruins" => ("ruins", &["minecraft:ocean_ruin_cold", "minecraft:ocean_ruin_warm"][..]),
        "temple" => ("temple", &["minecraft:desert_pyramid", "minecraft:jungle_pyramid", "minecraft:igloo", "minecraft:swamp_hut"][..]),
        "trail_ruins" => ("trail_ruins", &["minecraft:trail_ruins"][..]),
        "trial_chambers" => ("trial_chambers", &["minecraft:trial_chambers"][..]),
        _ => return None,
    })
}

fn locate(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // バイオームは保存してあるチャンクの中と生成の仕組みから探す（mobs/spawn.rs の locate_biome）。構造物は生成の仕組みから探す
    match a.next().as_deref() {
        Some("structure") => {
            let Some(name) = a.next() else { return syntax(a, o) };
            let from = [ctx.pos[0].floor() as i32, ctx.pos[2].floor() as i32];
            let found = locate_structure_group(&name).and_then(|(canon, keys)| {
                // 見つかる所は近い（村で 2〜3 輪）。見つからない種類（バイオームが合わない）だけ全部の輪を探して遅いので 12 輪まで
                crate::worldgen::server::locate_structure(ctx.dim, keys, from[0], from[1], 12, std::time::Duration::from_millis(std::env::var("KARO_LOCATE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(10000))).map(|r| (canon, r))
            });
            match found {
                Some((canon, (p, c, bb))) => {
                    // BDS の返事: 始まりのチャンクの真ん中（+8）。坑道は角・要塞は部屋・ジグソー（跡地・試練の間）は始まりの箱の位置
                    let (x, z) = match canon {
                        "stronghold" => (p[0], p[2]),
                        "mineshaft" => (c.0 * 16, c.1 * 16),
                        "trail_ruins" | "trial_chambers" => (bb[0] + (bb[2] - bb[0] + 1) / 2, bb[1] + (bb[3] - bb[1] + 1) / 2),
                        _ => (c.0 * 16 + 8, c.1 * 16 + 8),
                    };
                    let d = (((x - from[0]) as f64).powi(2) + ((z - from[1]) as f64).powi(2)).sqrt().floor() as i64;
                    o.ok("commands.locate.structure.success", sv![format!("minecraft:{canon}"), x, z, d]);
                }
                None => o.err("commands.locate.structure.fail.nostructurefound", vec![]),
            }
        }
        Some("biome") => {
            let name = a.next().unwrap_or_default();
            let from = [ctx.pos[0].floor() as i32, ctx.pos[2].floor() as i32];
            match crate::game::mobs::spawn::locate_biome(w.shared, &name, from) {
                Some((full, p)) => {
                    let d = (((p[0] - from[0]) as f64).powi(2) + ((p[2] - from[1]) as f64).powi(2)).sqrt().round() as i64;
                    o.ok("commands.locate.biome.success", sv![full, p[0], p[1], p[2], d]);
                }
                // minecraft: の無い名前・知らない名前は構文の誤り（12/22 BDS）
                None if !name.contains(':') => {
                    a.i -= 1;
                    syntax(a, o)
                }
                None => o.err("commands.locate.biome.fail", sv![name]),
            }
        }
        _ => syntax(a, o),
    }
}

/// いま保存する（ワールド・プレイヤー・状態）。
pub fn save_now(w: &mut W) -> Result<(), String> {
    for s in w.sessions.values() {
        s.save_data(w.shared);
    }
    crate::game::session::player_io::wait();
    w.shared.ws.mark_dirty();
    w.shared.ws.save(&w.shared.body, w.shared.time.load(std::sync::atomic::Ordering::Relaxed));
    crate::game::maps::save(w.shared);
    crate::game::lodestone::save(w.shared);
    // 動いているモブもチャンクの記録へ写す（/save hold の写しから karo-world export で BDS へ戻すため）
    w.ents.mobs.save_all(w.shared, &w.ents.items);
    if let Some(world) = w.shared.world() {
        world.save().map_err(|e| e.to_string())?;
    }
    crate::game::mobs::hanging::flush_taken();
    Ok(())
}

/// /save hold の tick の中の分: メモリの中だけ（ディスクへは書かない）。プレイヤーのデータは書くスレッドへ頼むだけ
fn hold_prepare(w: &mut W) {
    for s in w.sessions.values() {
        s.save_data(w.shared);
    }
    w.shared.ws.mark_dirty();
    crate::game::blocks::flush_all(w.shared);
    crate::game::redstone::drop_broken(w.sessions, w.shared, w.out, w.ents, w.rng);
    w.ents.mobs.save_all(w.shared, &w.ents.items);
}

/// 写すファイルの一覧（<ワールドのフォルダ名>/<相対パス>、長さ）。書きかけの一時ファイルは入れない
pub fn hold_file_list(root: &std::path::Path) -> Vec<(String, u64)> {
    let top = root.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let mut files = vec![];
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                stack.push(p);
            } else if !(name.ends_with(".tmp") || name.ends_with(".tmp-write") || name.ends_with(".pending")) {
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                let rel = p.strip_prefix(root).unwrap_or(&p).display().to_string();
                files.push((format!("{top}/{rel}"), len));
            }
        }
    }
    files.sort();
    files
}

fn save(w: &mut W, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("hold") => {
            // 保留中にもう一度: BDS は「The command is already running」（12/8 撮った）
            if w.shared.ws.save_hold.load(Ordering::SeqCst) {
                return o.err("commands.generic.running", vec![]);
            }
            // 12/8: 前は tick の中でその場で全部書いていた（Earth の大きさで 4 秒ほど全員が止まる）。
            // BDS と同じく、tick の中ではメモリの中の写し（プレイヤー・モブ・入れ物をチャンクの記録へ）だけ作り、
            // ディスクへ書くのは保存のスレッド（main.rs）に任せる。書き終わると save query が一覧を返す
            hold_prepare(w);
            crate::script::save_for_hold();
            w.shared.ws.hold_files.lock().unwrap().clear();
            w.shared.ws.hold_state.store(1, Ordering::SeqCst);
            w.shared.ws.save_hold.store(true, Ordering::SeqCst);
            crate::game::world_state::save_nudge();
            o.ok("commands.save.start", vec![]);
        }
        Some("query") => {
            // 保留していないときの query・resume は、BDS は「A previous save has not been completed.」（12/8 撮った）
            if !w.shared.ws.save_hold.load(Ordering::SeqCst) {
                return o.err("commands.save-on.notDone", vec![]);
            }
            match w.shared.ws.hold_state.load(Ordering::SeqCst) {
                2 => {}
                3 => return o.err("commands.save.failed", sv!["書けなかった（サーバーのログを見る）".to_string()]),
                // まだ書いている（BDS と同じ答え。一覧は出さない）
                _ => return o.ok("commands.save-on.notDone", vec![]),
            }
            o.ok("commands.save-all.success", vec![]);
            // BDS と同じく「<ワールドのフォルダ名>/<パス>:長さ」を並べる。長さは書き終えたときのもの（写すときはこの長さまで）
            let files = w.shared.ws.hold_files.lock().unwrap();
            o.msgs.push((files.iter().map(|(p, n)| format!("{p}:{n}")).collect::<Vec<_>>().join(", "), true, vec![]));
        }
        Some("resume") => {
            if !w.shared.ws.save_hold.swap(false, Ordering::SeqCst) {
                return o.err("commands.save-on.notDone", vec![]);
            }
            w.shared.ws.hold_state.store(0, Ordering::SeqCst);
            o.ok("commands.save-on.success", vec![]);
        }
        _ => syntax(a, o),
    }
}

// ---- 音・粒・画面 ----

fn playsound(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(sound) = a.next() else { return syntax(a, o) };
    let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
    let pos = a.pos().map(|c| resolve(ctx, &c, false));
    let volume = a.float().unwrap_or(1.0);
    let pitch = a.float().unwrap_or(1.0);
    let min_volume = a.float().unwrap_or(0.0);
    let mut n = 0;
    let mut heard = String::new();
    for t in ts {
        let Some(me) = w.feet(Ent::Player(t)) else { continue };
        // 位置を書かないときは、その人の目の高さから（BDS 1.26.70.3・12/23 par/SndA。~ ~ ~ と書いたときは足もと）
        let me = if pos.is_none() { [me[0], me[1] + 1.62, me[2]] } else { me };
        let at = pos.unwrap_or(me);
        let d = ((0..3).map(|i| (at[i] - me[i]).powi(2)).sum::<f64>()).sqrt();
        let range = (volume.max(1.0) * 16.0) as f64;
        let (at, vol) = if d > range {
            if min_volume <= 0.0 {
                o.err("commands.playsound.playerTooFar", sv![w.name(Ent::Player(t))]);
                continue;
            }
            // 遠い人には近くで小さく鳴らす
            let k = 2.0 / d;
            ([me[0] + (at[0] - me[0]) * k, me[1] + (at[1] - me[1]) * k, me[2] + (at[2] - me[2]) * k], min_volume)
        } else {
            (at, volume)
        };
        w.send(t, pc::play_sound(&sound, at.map(|v| v as f32), vol, pitch));
        n += 1;
        heard = w.name(Ent::Player(t));
    }
    // だれにも聞こえなければ playsound.failed（12/22 BDS）
    if n == 0 {
        o.msgs.retain(|m| m.0 != "commands.playsound.playerTooFar");
        return o.err("commands.playsound.failed", vec![]);
    }
    // 1 人なら success.single（音・名前）、2 人以上は success.multiple（音・人数）（12/8 BDS で確かめた）
    if n == 1 {
        o.ok("commands.playsound.success.single", sv![sound, heard]);
    } else if n > 1 {
        o.ok("commands.playsound.success.multiple", sv![sound, n]);
    }
}

fn stopsound(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let sound = a.next();
    for t in ts {
        w.send(t, pc::stop_sound(sound.as_deref().unwrap_or(""), sound.is_none()));
    }
    match sound {
        Some(s) => o.ok("commands.stopsound.success", sv![s]),
        None => o.ok("commands.stopsound.success.all", vec![]),
    }
}

fn particle(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(name) = a.next() else { return syntax(a, o) };
    let p = match a.pos() {
        Some(c) => resolve(ctx, &c, false),
        None => ctx.pos,
    };
    // 見えるのは近く（64 ブロック）の人だけ
    let pkt = pc::spawn_particle(0, p.map(|v| v as f32), &name);
    for t in w.players() {
        if let Some(f) = w.feet(Ent::Player(t)) {
            if (0..3).map(|i| (f[i] - p[i]).powi(2)).sum::<f64>() < 64.0 * 64.0 {
                w.send(t, pkt.clone());
            }
        }
    }
    o.ok("commands.spawnParticleEmitter.success", sv![name]);
}

fn camerashake(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("add") => {
            let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
            let intensity = a.float().unwrap_or(0.5);
            let secs = a.float().unwrap_or(1.0);
            if !ranged_f(intensity, 0.0, 4.0, o) || !ranged_f(secs, 0.01, f32::MAX, o) {
                return;
            }
            let ty = if a.eat("rotational") { 1 } else { a.eat("positional"); 0 };
            let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
            for t in ts {
                w.send(t, pc::camera_shake(intensity, secs, ty, 0));
            }
            o.ok("commands.screenshake.success", sv![names]);
        }
        Some("stop") => {
            let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
            let names = join_names(w, &ts.iter().map(|&i| Ent::Player(i)).collect::<Vec<_>>());
            for t in ts {
                w.send(t, pc::camera_shake(0.0, 0.0, 0, 1));
            }
            o.ok("commands.screenshake.successStop", sv![names]);
        }
        _ => syntax(a, o),
    }
}

fn fog(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let mode = a.next();
    for t in ts {
        let s = w.sessions.get_mut(&t).unwrap();
        let n = s.identity.display_name.clone();
        match mode.as_deref() {
            Some("push") => {
                let (Some(fog), Some(uid)) = (a.toks.get(a.i).map(|t| t.s.clone()), a.toks.get(a.i + 1).map(|t| t.s.clone())) else { return syntax(a, o) };
                if s.extra.fog.len() >= 64 {
                    o.err("commands.fog.limitReached", sv![n]);
                    continue;
                }
                s.extra.fog.push((uid.clone(), fog));
                o.ok("commands.fog.success.push", sv![n, uid]);
            }
            Some(m @ ("pop" | "remove")) => {
                let Some(uid) = a.toks.get(a.i).map(|t| t.s.clone()) else { return syntax(a, o) };
                let before = s.extra.fog.len();
                if m == "pop" {
                    if let Some(i) = s.extra.fog.iter().rposition(|f| f.0 == uid) {
                        s.extra.fog.remove(i);
                    }
                } else {
                    s.extra.fog.retain(|f| f.0 != uid);
                }
                if s.extra.fog.len() == before {
                    o.err("commands.fog.invalidUserId", sv![n, uid]);
                    continue;
                }
                o.ok(if m == "pop" { "commands.fog.success.pop" } else { "commands.fog.success.remove" }, sv![n, uid]);
            }
            _ => return syntax(a, o),
        }
        let stack: Vec<String> = s.extra.fog.iter().map(|f| f.1.clone()).collect();
        s.queue(pc::player_fog(&stack));
    }
}

const HUD: &[&str] = &[
    "paperdoll", "armor", "tooltips", "touch_controls", "crosshair", "hotbar", "health", "progress_bar", "hunger", "air_bubbles", "horse_health", "status_effects", "item_text",
];

fn hud(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    let vis = match a.next().as_deref() {
        Some("hide") => 0,
        Some("reset") => 1,
        _ => return syntax(a, o),
    };
    let els: Vec<i32> = match a.next().as_deref() {
        None | Some("all") => (0..HUD.len() as i32).collect(),
        Some(e) => match HUD.iter().position(|h| *h == e) {
            Some(i) => vec![i as i32],
            None => {
                a.i -= 1;
                return syntax(a, o);
            }
        },
    };
    for t in ts {
        w.send(t, pc::set_hud(&els, vis));
    }
    o.ok("commands.hud.success", vec![]);
}

/// 小数の範囲（tooSmall/tooBig [書いた数 端]・小数 2 桁。12/22 BDS）
fn ranged_f(v: f32, lo: f32, hi: f32, o: &mut Out) -> bool {
    if v < lo {
        o.err("commands.generic.num.tooSmall", sv![format!("{v:.2}"), format!("{lo:.2}")]);
    } else if v > hi {
        o.err("commands.generic.num.tooBig", sv![format!("{v:.2}"), format!("{hi:.2}")]);
    }
    (lo..=hi).contains(&v)
}

fn music(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // 統合版の /music は音楽の再生キュー。ここでは PlaySound・StopSound で近いことをする
    let ts: Vec<ConnId> = match ctx.executor {
        Some(Ent::Player(i)) => vec![i],
        _ => w.players(),
    };
    match a.next().as_deref() {
        Some(m @ ("play" | "queue")) => {
            let Some(track) = a.next() else { return o.err("commands.music.failure.emptyTrackName", vec![]) };
            let vol = a.float().unwrap_or(1.0);
            let fade = a.float().unwrap_or(0.0);
            if !ranged_f(vol, 0.01, 1.0, o) || !ranged_f(fade, 0.0, 10.0, o) {
                return;
            }
            for t in ts {
                if let Some(p) = w.feet(Ent::Player(t)) {
                    w.send(t, pc::play_sound(&track, p.map(|v| v as f32), vol, 1.0));
                }
            }
            o.ok(if m == "play" { "commands.music.success.playAction" } else { "commands.music.success.queueAction" }, sv![track]);
        }
        Some("stop") => {
            if a.float().is_some_and(|f| !ranged_f(f, 0.0, 10.0, o)) {
                return;
            }
            for t in ts {
                w.send(t, pc::stop_sound("", true));
            }
            o.ok("commands.music.success.stopAction", vec![]);
        }
        Some("volume") => {
            let Some(v) = a.float() else { return syntax(a, o) };
            // 0 はよい（12/22 BDS）
            if v != 0.0 && !ranged_f(v, 0.01, 1.0, o) {
                return;
            }
            o.ok("commands.music.success.volumeAction", sv![format!("{v:.2}")]);
        }
        _ => syntax(a, o),
    }
}

// ---- 持ち物・エンティティ ----

fn kill(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    // 運営の指示（12/18）: 位置・数の引数が無い @e の /kill は、どの次元から打っても全部の次元の物に効かせる
    // （BDS の @e は実行者の次元だけ。オーバーワールドやコンソールから kill @e[type=item] を打ってもネザーの落とし物が消えなかった）。
    // ほかのコマンドの @e は BDS どおり実行者の次元だけ（アドオンが次元ごとに打つ命令を変えないため）
    let every_dim = match a.peek().map(|t| selector::parse(t)) {
        Some(Ok(Target::Sel('e', s))) => {
            s.x.is_none() && s.y.is_none() && s.z.is_none() && s.r.is_none() && s.rm.is_none() && s.dx.is_none() && s.dy.is_none() && s.dz.is_none() && s.c.is_none()
        }
        _ => false,
    };
    let ts = if every_dim {
        let Ok(t) = selector::parse(&a.next().unwrap()) else { return };
        let mut v: Vec<Ent> = vec![];
        for d in super::dim::all() {
            let mut c = ctx.clone();
            c.dim = d;
            for e in selector::select(w, &c, &t) {
                if !v.contains(&e) {
                    v.push(e);
                }
            }
        }
        if v.is_empty() {
            o.err("commands.generic.noTargetMatch", vec![]);
            return;
        }
        v
    } else {
        let Some(ts) = targets(w, ctx, a, o, true) else { return };
        ts
    };
    let mut done = vec![];
    for e in ts {
        let n = w.name(e);
        match e {
            Ent::Player(id) => {
                let s = w.sessions.get_mut(&id).unwrap();
                // 死んで復活待ちの人も「倒した」と返す（12/8 BDS で続けて打って確かめた）
                if s.dead {
                    done.push(n);
                    continue;
                }
                // クリエイティブ・スペクテイターには効かない（画面の上で死ねず、体力 0 のまま動けてしまうため。運営の指示）
                if matches!(s.game_mode, 1 | 6) {
                    // BDS: 成功の印つきだが数えない文を出し、だれも倒せなければ noTargetMatch（12/8 BDS で確かめた）
                    o.msgs.push(("commands.kill.attemptKillPlayerCreative".into(), true, vec![]));
                    continue;
                }
                s.damage(w.shared, f32::MAX / 4.0, "death.attack.generic");
            }
            Ent::Item(r) => {
                if w.ents.items.remove(&r).is_some() {
                    crate::script::events::owner_gone(r);
                    w.broadcast(&pk::remove_actor(r as i64));
                    w.shared.ws.entity_tags.lock().unwrap().remove(&r);
                }
            }
            Ent::Mob(r) => {
                if !super::mobs::kill(w.ents, r) {
                    continue;
                }
            }
            Ent::Proj(r) => {
                if !w.ents.proj_remove(w.sessions, w.out, r, true) {
                    continue;
                }
            }
        }
        done.push(n);
    }
    if !done.is_empty() {
        o.ok("commands.kill.successful", sv![done.join(", ")]);
        o.success += done.len() as u32 - 1;
    } else {
        o.err("commands.generic.noTargetMatch", vec![]);
    }
}

/// /summon <種類> [位置] [yRot xRot] [出来事] [名前] ・ /summon <種類> <名前> [位置]（facing は向きだけ無視）
fn summon(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ty) = a.next() else { return syntax(a, o) };
    // 読み込んでいない所には出せない（12/22 BDS: 雷・TNT・防具立ても failed）
    {
        let at = a.i;
        if a.peek().is_some_and(|t| super::cmd_parse::split_coords(t).is_none()) {
            a.next();
        }
        let p = a.pos().map(|c| resolve(ctx, &c, true)).unwrap_or(ctx.pos);
        a.i = at;
        let b = block_of(p);
        if !w.loaded(ctx.dim, b[0] >> 4, b[2] >> 4) {
            return o.err("commands.summon.failed", vec![]);
        }
    }
    // 雷・花火はモブではない（mobs/lightning.rs・mobs/firework.rs）
    let short = ty.trim_start_matches("minecraft:");
    if short == "lightning_bolt" || short == "fireworks_rocket" {
        let p = match a.pos() {
            Some(c) => resolve(ctx, &c, true),
            None => ctx.pos,
        };
        let pos = [p[0] as f32, p[1] as f32, p[2] as f32];
        let _dim = super::dim::enter(ctx.dim);
        if short == "lightning_bolt" {
            let mut m = std::mem::take(&mut w.ents.mobs);
            super::mobs::lightning::strike(&mut m, w.shared, w.sessions, w.out, pos, None);
            w.ents.mobs = m;
        } else {
            super::mobs::firework::launch(w.ents, w.sessions, w.shared, None, pos, None, None, w.out, w.rng);
        }
        return o.ok("commands.summon.success", vec![]);
    }
    // 火のついた TNT（mobs/tnt.rs）。BDS と同じく着火済みで出る: 導火線 80・横へ 0.02 のでたらめな向きと上へ 0.2・火をつけた音なし
    // （12/7 BDS 1.26.66 を gt-join tntcap で撮った）。tntexplodes が false でも出て、導火線が尽きると爆発せずに消える
    if short == "tnt" {
        let p = match a.pos() {
            Some(c) => resolve(ctx, &c, true),
            None => ctx.pos,
        };
        let pos = [p[0] as f32, p[1] as f32, p[2] as f32];
        let _dim = super::dim::enter(ctx.dim);
        let mut m = std::mem::take(&mut w.ents.mobs);
        // 出してから 81 tick で爆発（BDS 1.26.70.3 12/24 bp/KaroTn3。信号・火打石でつけた TNT は 80 のまま合っている）
        super::mobs::tnt::spawn(&mut m, w.shared, w.sessions, w.out, w.rng, pos, super::mobs::tnt::FUSE + 1, None); // /summon・spawnEntity も火をつけた時と同じに跳ね上がる（BDS 1.26.70.3 12/23・bp/KaroRgB: 高さ 14 から 14.16→14.28→14.35→14.38）
        w.ents.mobs = m;
        return o.ok("commands.summon.success", vec![]);
    }
    // エヴォーカーの牙（mobs/evoker.rs。BDS 1.26.70.3 で成功）
    if short == "evocation_fang" {
        let p = match a.pos() {
            Some(c) => resolve(ctx, &c, true),
            None => ctx.pos,
        };
        let pos = [p[0] as f32, p[1] as f32, p[2] as f32];
        super::mobs::evoker::summon(&mut w.ents.mobs, w.shared, w.sessions, pos, ctx.dim, w.out);
        return o.ok("commands.summon.success", vec![]);
    }
    // 投げ物と矢（mobs/thrown.rs・mobs/arrows.rs）。その場に速さ 0 で出て落ちる。BDS 1.26.70.3 で通ったものだけ
    // （12/9: ice_ball・snowball・egg・arrow・xp_bottle・splash_potion・wind_charge_projectile は成功。
    //  ender_pearl・thrown_trident・fireball・small_fireball・llama_spit・fishing_hook・shulker_bullet・dragon_fireball・wither_skull・item は構文の誤り）
    {
        use super::mobs::thrown::Kind;
        let kind = match short {
            "ice_ball" => Some(Some(Kind::IceBall)),
            "snowball" => Some(Some(Kind::Snowball)),
            "egg" => Some(Some(Kind::Egg(0))),
            "xp_bottle" => Some(Some(Kind::XpBottle)),
            "splash_potion" => Some(Some(Kind::Potion(0, false))),
            "wind_charge_projectile" => Some(Some(Kind::WindCharge(false))),
            "arrow" => Some(None),
            _ => None,
        };
        if let Some(kind) = kind {
            let p = match a.pos() {
                Some(c) => resolve(ctx, &c, true),
                None => ctx.pos,
            };
            let pos = [p[0] as f32, p[1] as f32, p[2] as f32];
            let _dim = super::dim::enter(ctx.dim);
            match kind {
                Some(k) => super::mobs::thrown::dispense(w.ents, w.sessions, w.shared, k, pos, [0.0; 3], w.out),
                None => {
                    super::mobs::arrows::dispense(w.ents, w.sessions, w.shared, pos, [0.0; 3], Default::default(), w.out);
                }
            }
            return o.ok("commands.summon.success", vec![]);
        }
    }
    // 知らない種類は構文の誤り（その語を指す。12/8 BDS で確かめた）
    let Some(def) = super::mobs::tables().find(&ty) else {
        a.i = 1;
        return syntax(a, o);
    };
    // is_summonable が false の種類をそのまま書くと、BDS は種類の一覧に無いので構文の誤り（villager_v2・zombie_villager_v2・投げ物など。
    // 別名の villager・zombie_villager は通る。12/8 BDS 1.26.66 で確かめた）
    let full = if ty.contains(':') { ty.to_ascii_lowercase() } else { format!("minecraft:{}", ty.to_ascii_lowercase()) };
    if !super::mobs::tables().defs[def].summonable && super::mobs::tables().defs[def].id == full {
        a.i = 1;
        return syntax(a, o);
    }
    let mut name = None;
    let mut c = None;
    // BDS 1.26.66 の形（どれも前から順に省ける。飛ばして先へは書けない）:
    //   summon <種類> [座標] [yRot] [xRot] [出来事] [名前]
    //   summon <種類> [座標] facing <相手|座標> [出来事] [名前]
    //   summon <種類> <名前> [座標]
    // 座標のすぐあとに出来事を書く形（向きなし）は commands.generic.syntax（12/8 BDS で確かめた。gt-join gear）
    match a.peek() {
        Some(t) if super::cmd_parse::split_coords(t).is_none() && t.parse::<f64>().is_err() && t != "facing" => {
            name = a.next();
            c = a.pos();
            if !a.done() {
                return syntax(a, o);
            }
        }
        Some(_) => {
            c = a.pos();
            if c.is_none() {
                return syntax(a, o);
            }
        }
        None => {}
    }
    let mut yaw = ctx.rot[0];
    let mut event = None;
    if name.is_none() && !a.done() {
        if a.eat("facing") {
            if a.pos().is_none() && a.next().is_none() {
                return syntax(a, o); // 向く相手（セレクタ）か座標が要る
            }
        } else {
            let Some(r) = a.rot() else { return syntax(a, o) };
            yaw = r.v as f32 + if r.kind == CoordKind::Rel { ctx.rot[0] } else { 0.0 };
            if !a.done() && a.rot().is_none() {
                return syntax(a, o);
            }
        }
        event = a.next().map(|e| super::cmd_parse::unquote(&e));
        name = a.next();
        if !a.done() {
            return syntax(a, o);
        }
    }
    let p = match c {
        Some(c) => resolve(ctx, &c, true),
        None => ctx.pos,
    };
    let pos = [p[0] as f32, p[1] as f32, p[2] as f32];
    // karo の entitySpawn（before）: 取消すると出さない（スクリプトの runCommand からは入れ子なので呼ばれない。script/kevents_dmg.rs）
    if crate::script::kevents_dmg::spawn_before(def, pos, ctx.dim, "Command") {
        return o.err("commands.summon.failed", vec![]);
    }
    // 経験値オーブは本物のオーブ（xp.rs。経験値 1）を出す（12/23 まで、寄らず拾えないモブを出していた）
    if super::mobs::tables().defs[def].id == super::xp::ORB_ID {
        let _d = super::dim::enter(ctx.dim);
        w.ents.orbs.spawn_one(w.shared, w.sessions, w.out, pos, 1, w.rng);
        return o.ok("commands.summon.success", vec![]);
    }
    let rid = super::mobs::summon_ex(w.ents, w.shared, def, pos, yaw, name.map(|n| super::cmd_parse::unquote(&n)), event.as_deref());
    // BDS は /summon したモブごとに LevelSoundEvent spawn を送る（12/8 gt-join griefsnd。音があるのはウィザー・銅のゴーレムなど）
    // 水の中に出すと spawn の代わりに ambient.in.water（BDS 1.26.66。super::mobs::summon_sound）
    if let Some(m) = w.ents.mobs.list.get(&rid) {
        // 出たときのイベントを書いた /summon は spawn を鳴らさない・高さは目の所（体の高さ × 0.85）。12/22 BDS で 20 通り見た
        let snd = super::mobs::summon_sound(w.shared, m);
        if snd != "spawn" || event.is_none() {
            let pk = super::mobs::voice(m, snd);
            w.out.broadcast(w.sessions, &pk, None);
        }
    }
    o.ok("commands.summon.success", vec![]);
}

fn item_name(s: &str) -> String {
    if s.contains(':') { s.to_ascii_lowercase() } else { format!("minecraft:{}", s.to_ascii_lowercase()) }
}

/// give/replaceitem の components（can_place_on・can_destroy・item_lock・keep_on_death）を NBT にする。
/// 誤りの文は BDS 1.26.70.3 のまま（12/22）
fn components(w: &W, json: &str, nbt: &mut crate::proto::nbt::Compound) -> Result<(), String> {
    use crate::proto::nbt::Value;
    let none = || "No data was provided.".to_string();
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| none())?;
    let obj = v.as_object().filter(|o| !o.is_empty()).ok_or_else(none)?;
    for (k, c) in obj {
        let bad = || format!("Component '{k}' could not be updated.");
        if !matches!(k.strip_prefix("minecraft:").unwrap_or(k), "can_place_on" | "can_destroy" | "item_lock" | "keep_on_death") {
            return Err(format!("Component '{k}' is not a supported component."));
        }
        if !c.is_object() {
            return Err(format!("Component '{k}' was not an object."));
        }
        match k.as_str() {
            "minecraft:can_place_on" | "can_place_on" | "minecraft:can_destroy" | "can_destroy" => {
                let blocks: Vec<String> = c["blocks"].as_array().ok_or_else(bad)?.iter().filter_map(|b| b.as_str()).map(item_name).collect();
                if blocks.is_empty() || blocks.iter().any(|b| w.shared.blocks.default_of(b).is_none()) {
                    return Err(bad());
                }
                nbt.insert(if k.contains("place") { "CanPlaceOn" } else { "CanDestroy" }, Value::List(8, blocks.into_iter().map(Value::String).collect()));
            }
            "minecraft:item_lock" | "item_lock" => {
                let m = match c["mode"].as_str() {
                    Some("lock_in_slot") => 1,
                    Some("lock_in_inventory") => 2,
                    _ => return Err(bad()),
                };
                nbt.insert("minecraft:item_lock", Value::Byte(m));
            }
            "minecraft:keep_on_death" | "keep_on_death" => {
                nbt.insert("minecraft:keep_on_death", Value::Byte(1));
            }
            _ => return Err(format!("Component '{k}' is not a supported component.")),
        }
    }
    Ok(())
}

/// アイテムを作る（名前・数・data・components）。
/// 色が data だった昔の名前（wool 3 → light_blue_wool。BDS は今の名前の物を渡す。12/8 BDS で確かめた）
fn legacy_color_item(n: &str, data: u32) -> Option<String> {
    const COLORS: [&str; 16] = [
        "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
    ];
    let base = match n.strip_prefix("minecraft:")? {
        "wool" => "wool",
        "carpet" => "carpet",
        "concrete" => "concrete",
        "concrete_powder" => "concrete_powder",
        "stained_glass" => "stained_glass",
        "stained_glass_pane" => "stained_glass_pane",
        "stained_hardened_clay" => "terracotta",
        _ => return None,
    };
    Some(format!("minecraft:{}_{base}", COLORS.get(data as usize)?))
}

/// コマンドでは作れないアイテム名か（アイテムの表に番号はあるが、BDS のコマンドが受け付けない名前。
/// 二重ハーフ・ケーキに立てたろうそく・壁の看板・lit_furnace など。BDS 1.26.70.3 で測った一覧）
fn not_command_item(name: &str) -> bool {
    static L: std::sync::OnceLock<std::collections::HashSet<&'static str>> = std::sync::OnceLock::new();
    let l = L.get_or_init(|| include_str!("../../data/vanilla/1.26.66/not_command_items.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect());
    l.contains(name.strip_prefix("minecraft:").unwrap_or(name))
}

/// 昔のアイテム名・データ値 → 今のアイテム（BDS 1.26.70.3 で測った表。stone 1 → granite・boat 3 → jungle_boat・
/// spawn_egg 10 → chicken_spawn_egg・reeds → sugar_cane・stone_block_slab2 0 → red_sandstone_slab など）
fn command_item_alias(name: &str, data: u32) -> Option<(&'static str, u32)> {
    static T: std::sync::OnceLock<HashMap<(&'static str, u32), (&'static str, u32)>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        include_str!("../../data/vanilla/1.26.66/command_item_aux.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .filter_map(|l| {
                let mut it = l.split('\t');
                Some(((it.next()?, it.next()?.parse().ok()?), (it.next()?, it.next()?.parse().ok()?)))
            })
            .collect()
    });
    let short = name.strip_prefix("minecraft:").unwrap_or(name).to_ascii_lowercase();
    t.get(&(short.as_str(), data)).copied()
}

fn make_stack(w: &W, name: &str, count: u8, data: u32, comps: Option<&str>) -> Result<Stack, (String, Vec<String>)> {
    let mut n = item_name(name);
    let mut data = data;
    if not_command_item(&n) {
        return Err(("commands.give.item.notFound".into(), sv![name]));
    }
    // 測った表にある組は、そのとおりに渡す
    let mut aliased = false;
    if let Some((m, d)) = command_item_alias(&n, data) {
        let m = format!("minecraft:{m}");
        if w.shared.tables.by_name(&m).is_some() {
            n = m;
            data = d;
            aliased = true;
        }
    }
    if aliased {
    } else if let Some(m) = legacy_color_item(&n, data).filter(|m| w.shared.tables.by_name(m).is_some()) {
        n = m;
        data = 0;
    }
    // 今のブロックの表に無い昔の名前（fence・log・planks・leaves・coral・monster_egg・skull など）は、今の名前の物を渡す
    // （BDS 1.26.70.3: replaceitem … fence → oak_fence の物。前は昔の名前のままの物を渡していて、置けなかった）
    if !aliased && w.shared.blocks.default_of(&n).is_none() {
        let (m, md) = super::mobs::defs::modern_name(&w.shared.tables, n.clone(), data);
        if m != n && w.shared.tables.by_name(&m).is_some() {
            n = m;
            data = md;
        } else if let Some(b) = crate::world::upgrade::legacy_meta(&n, data as u16).and_then(|st| w.shared.blocks.resolve(&n, st, crate::world::upgrade::legacy_version())) {
            if b.name != n && w.shared.tables.by_name(&b.name).is_some() {
                n = b.name.clone();
                data = 0;
            }
        }
    }
    let Some(info) = w.shared.tables.by_name(&n) else { return Err(("commands.give.item.notFound".into(), sv![name])) };
    let mut nbt = crate::proto::nbt::Compound::new();
    if let Some(c) = comps {
        components(w, c, &mut nbt).map_err(|e| (e, vec![]))?;
    }
    let mut block_rid = w.shared.tables.item_block(&n, data);
    // きのこブロックは、コマンドで作った物は既定の状態（huge_mushroom_bits 0 = 全部の面が穴。BDS 1.26.70.3。
    // クリエイティブの持ち物の物は 14 = 全部の面がかさ）
    if n.ends_with("_mushroom_block") && data == 0 {
        if let Some(b) = w.shared.blocks.default_of(&n) {
            block_rid = b.network_hash;
        }
    }
    // 耐久のある物のデータ値は「減り」（BDS 1.26.70.3: give … diamond_pickaxe 1 100 → スクリプトの durability.damage が 100。
    // 前は meta に入れたままで、減っていない物を渡していた）
    if info.durability > 0 && data > 0 {
        nbt.insert("Damage", crate::proto::nbt::Value::Int(data as i32));
        data = 0;
    }
    let mut st = Stack { id: info.id, meta: data, count, block_rid, nbt: (!nbt.0.is_empty()).then_some(nbt), stack_id: 0 };
    // 花火・花火の星・旗は、作業台で作った物と同じ中の情報が付く（BDS 1.26.70.3・12/25 par/bp/KaroRod1: give firework_rocket → Fireworks、
    // give banner 1 4 → Type 0、give firework_star 1 4 → 4 の色。スクリプトの new ItemStack には付かない）
    w.shared.tables.fill_made(&mut st, &n);
    Ok(st)
}

/// 相手へ届く知らせ（BDS は Text の type 10 で rawtext の JSON。引数なしは "with":{"rawtext":null}。末尾に改行。12/8 BDS で確かめた）
pub fn victim_text(key: &str, params: &[&str]) -> Vec<u8> {
    let with = if params.is_empty() {
        serde_json::json!({ "rawtext": null })
    } else {
        serde_json::json!({ "rawtext": params.iter().map(|p| serde_json::json!({ "text": p })).collect::<Vec<_>>() })
    };
    let j = serde_json::json!({ "rawtext": [{ "translate": key, "with": with }] });
    pc::text_object(10, &format!("{j}\n"))
}

fn lock_keys() -> &'static HashMap<String, String> {
    static T: std::sync::OnceLock<HashMap<String, String>> = std::sync::OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../../data/vanilla/1.26.66/item_lockeys.json")).unwrap_or_default())
}

/// アイテムの英語の表示名（BDS の返事は en_US の名前。"minecraft:diamond_sword" → "Diamond Sword"。
/// 表は持っていないので、名前の語を大文字で始めて並べる。多くはこれで BDS と同じ）
/// /give・/replaceitem の返事に出す名前。アドオンの物は翻訳キーのまま（BDS 1.26.70.3: item.mc:vinegar・item.karo:candy.name）
/// data で名前が変わる物（ベッド・旗・ポーション）は data も見る（12/22 BDS: bed 14 → Red Bed・banner 4 → Blue Banner・potion 5 → Potion of Night Vision）
pub fn item_label(w: &W, id: &str, data: u32) -> String {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    if id.contains(':') && !id.starts_with("minecraft:") {
        return crate::game::addon_items::addon_lk(id, w.shared.blocks.default_of(id).is_some());
    }
    const COLORS: [&str; 16] = ["white", "orange", "magenta", "lightBlue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"];
    const POTIONS: [&str; 47] = [
        "emptyPotion", "mundane", "mundane", "thick", "awkward", "nightVision", "nightVision", "invisibility", "invisibility", "jump", "jump", "jump", "fireResistance", "fireResistance", "moveSpeed", "moveSpeed",
        "moveSpeed", "moveSlowdown", "moveSlowdown", "waterBreathing", "waterBreathing", "heal", "heal", "harm", "harm", "poison", "poison", "poison", "regeneration", "regeneration", "regeneration",
        "damageBoost", "damageBoost", "damageBoost", "weakness", "weakness", "wither", "turtleMaster", "turtleMaster", "turtleMaster", "slowFalling", "slowFalling", "moveSlowdown", "windCharged", "weaving",
        "oozing", "infested",
    ];
    let of = |k: String| crate::console::en(&k).map(String::from);
    let potion = |tail: &str| POTIONS.get(data as usize).and_then(|p| of(format!("potion.{p}.{tail}")));
    let by_data = match short {
        "bed" => COLORS.get(data as usize).and_then(|c| of(format!("item.bed.{c}.name"))),
        "banner" => 15usize.checked_sub(data as usize).and_then(|i| of(format!("item.banner.{}.name", COLORS[i]))),
        "potion" => potion("name"),
        "splash_potion" => potion("splash.name"),
        "lingering_potion" => potion("linger.name"),
        "spawn_egg" => Some("item.spawn_egg.name".into()),
        _ => None,
    };
    if let Some(v) = by_data {
        return v;
    }
    // 翻訳キーが名前と違う物（ScriptAPI の localizationKey の表）
    if let Some(v) = lock_keys().get(id).and_then(|k| crate::console::en(k)) {
        return v.to_string();
    }
    if let Some(v) = super::cmd_lang::en(&format!("item.{short}.name")).or_else(|| super::cmd_lang::en(&format!("tile.{short}.name"))) {
        return v.to_string();
    }
    short
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// give・replaceitem の data（0〜32767。外は num.tooSmall・num.tooBig。12/22 BDS）。書いていなければ 0
fn item_data(a: &mut Args, o: &mut Out) -> Option<u32> {
    let d = a.int().unwrap_or(0);
    ranged(d, 0, 32767, o).then_some(d as u32)
}

/// 数が lo〜hi か。外なら num.tooSmall・num.tooBig を返す
fn ranged(v: i32, lo: i32, hi: i32, o: &mut Out) -> bool {
    if v < lo {
        o.err("commands.generic.num.tooSmall", sv![v, lo]);
    } else if v > hi {
        o.err("commands.generic.num.tooBig", sv![v, hi]);
    }
    (lo..=hi).contains(&v)
}

fn give(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return };
    if a.peek().is_some_and(crate::game::addon_items::hidden_in_commands) {
        return syntax(a, o);
    }
    let Some(item) = a.next() else { return syntax(a, o) };
    let amount = a.int().unwrap_or(1);
    if !(1..=32767).contains(&amount) {
        return o.err(if amount < 1 { "commands.generic.num.tooSmall" } else { "commands.generic.num.tooBig" }, sv![amount, if amount < 1 { 1 } else { 32767 }]);
    }
    let Some(data) = item_data(a, o) else { return };
    let comps = a.rest();
    let proto = match make_stack(w, &item, 1, data, comps) {
        Ok(s) => s,
        Err((k, p)) => return o.err(&k, p),
    };
    let max = w.shared.tables.max_count(proto.id).max(1) as i32;
    let shown = item_label(w, w.shared.tables.name(proto.id), proto.meta);
    for t in ts {
        // 渡すのは 36 枠ぶんまで（12/22 BDS: 32767 個で持ち物は 2304 個・足もとには落ちない。前は残り 3 万個を 476 個の落とし物にしていた）
        let mut left = amount.min(36 * max);
        let mut drops = vec![];
        {
            let s = w.sessions.get_mut(&t).unwrap();
            while left > 0 {
                let n = left.min(max);
                left -= n;
                let mut st = proto.clone();
                st.count = n as u8;
                let (rest, _) = s.inv.add(st, &w.shared.tables);
                if let Some(r) = rest {
                    drops.push(r);
                }
            }
            s.send_inventory(w.shared);
            // 受け取った「ぽふっ」（BDS 1.26.70.3・12/23 par/SndA: 1 人に 1 回・目の高さ・周りの人にも。持ち物がいっぱいで
            // 全部足もとに落ちても鳴る。addItem・/replaceitem では鳴らない）。12/23 まで送っておらず、チケットの受け取りが無音だった
            s.sound("pop", 1.62, -1, "");
        }
        // 入りきらない分は足もとに落とす
        let pos = w.feet(Ent::Player(t)).unwrap_or_default().map(|v| v as f32);
        for d in drops {
            w.ents.spawn_item(w.shared, w.sessions, w.out, d, [pos[0], pos[1] + 0.5, pos[2]], [0.0; 3], 0);
        }
        let n = w.name(Ent::Player(t));
        o.ok("commands.give.success", sv![shown, amount, n]);
        // 本人への知らせは 36 枠ぶんまでの数（32767 個 → 2304。持ち物がいっぱいで足もとに落ちても数は変わらない。12/8 BDS で確かめた）
        let got = amount.min(36 * max);
        w.send_feedback(t, victim_text("commands.give.successRecipient", &[&shown, &got.to_string()]));
    }
}

fn clear(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = player_targets(w, ctx, a, o, true) else { return };
    let item = match a.next() {
        Some(n) => match w.shared.tables.by_name(&item_name(&n)) {
            Some(i) => Some(i.id),
            None => return o.err("commands.give.item.notFound", sv![n]),
        },
        None => None,
    };
    let data = a.int().unwrap_or(-1);
    let max = a.int().unwrap_or(-1);
    // どちらも -1 から（12/22 BDS）
    if !ranged(data, -1, i32::MAX, o) || !ranged(max, -1, i32::MAX, o) {
        return;
    }
    for t in ts {
        let s = w.sessions.get_mut(&t).unwrap();
        let n = s.identity.display_name.clone();
        let mut removed = 0i32;
        let mut budget = if max < 0 { i32::MAX } else { max };
        let test = max == 0;
        // カーソルの物（UI の 0）も消す（BDS 26.70.3 の /clear は画面で掴んだ物も数えて消す。12/12 gt-join ohe）
        for v in [&mut s.inv.main[..], &mut s.inv.armor[..], &mut s.inv.offhand[..], &mut s.inv.ui[..1]] {
            for slot in v.iter_mut() {
                let Some(st) = slot else { continue };
                if item.is_some_and(|i| i != st.id) || (data >= 0 && st.meta != data as u32) {
                    continue;
                }
                if test {
                    removed += st.count as i32;
                    continue;
                }
                let take = (st.count as i32).min(budget);
                if take <= 0 {
                    continue;
                }
                budget -= take;
                removed += take;
                if take >= st.count as i32 {
                    *slot = None;
                } else {
                    st.count -= take as u8;
                }
            }
        }
        if !test && removed > 0 {
            s.send_inventory(w.shared);
            s.events.push(super::session::Event::Equipment);
        }
        if removed == 0 {
            o.err("commands.clear.failure.no.items", sv![n]);
        } else if test {
            o.ok("commands.clear.testing", sv![n, removed]);
        } else {
            o.ok("commands.clear.success", sv![n, removed]);
        }
    }
}

/// エンチャント（BDS の Enchant 列挙の順＝番号、最大レベル）。
const ENCHANTS: &[(&str, i16)] = &[
    ("protection", 4), ("fire_protection", 4), ("feather_falling", 4), ("blast_protection", 4), ("projectile_protection", 4), ("thorns", 3),
    ("respiration", 3), ("depth_strider", 3), ("aqua_affinity", 1), ("sharpness", 5), ("smite", 5), ("bane_of_arthropods", 5), ("knockback", 2),
    ("fire_aspect", 2), ("looting", 3), ("efficiency", 5), ("silk_touch", 1), ("unbreaking", 3), ("fortune", 3), ("power", 5), ("punch", 2),
    ("flame", 1), ("infinity", 1), ("luck_of_the_sea", 3), ("lure", 3), ("frost_walker", 2), ("mending", 1), ("binding", 1), ("vanishing", 1),
    ("impaling", 5), ("riptide", 3), ("loyalty", 3), ("channeling", 1), ("multishot", 1), ("piercing", 4), ("quick_charge", 3), ("soul_speed", 3),
    ("swift_sneak", 3), ("wind_burst", 3), ("density", 5), ("breach", 4), ("lunge", 3),
];

/// ENCHANTS と同じ順の翻訳キー（en_US.lang の enchantment.*）
const ENCHANT_KEYS: &[&str] = &[
    "protect.all", "protect.fire", "protect.fall", "protect.explosion", "protect.projectile", "thorns", "oxygen", "waterWalker", "waterWorker",
    "damage.all", "damage.undead", "damage.arthropods", "knockback", "fire", "lootBonus", "digging", "untouching", "durability", "lootBonusDigger",
    "arrowDamage", "arrowKnockback", "arrowFire", "arrowInfinite", "lootBonusFishing", "fishingSpeed", "frostwalker", "mending", "curse.binding",
    "curse.vanishing", "tridentImpaling", "tridentRiptide", "tridentLoyalty", "tridentChanneling", "crossbowMultishot", "crossbowPiercing",
    "crossbowQuickCharge", "soul_speed", "swift_sneak", "heavy_weapon.windburst", "heavy_weapon.density", "heavy_weapon.breach", "lunge",
];

fn enchant(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    use crate::proto::nbt::{Compound, Value};
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let Some(e) = a.next() else { return syntax(a, o) };
    let id = match e.parse::<usize>() {
        Ok(i) => i,
        Err(_) => match ENCHANTS.iter().position(|x| x.0 == e) {
            Some(i) => i,
            // 知らない名前・minecraft: 付きは構文の誤り（12/22 BDS）
            None => {
                a.i -= 1;
                return syntax(a, o);
            }
        },
    };
    let Some(&(ename, _)) = ENCHANTS.get(id) else { return o.err("commands.enchant.notFound", sv![id as u8]) };
    // 運営の要望（12/15）: BDS は定義の最大レベルを超えると断るが、KDS は超えて付けられる（オーバーエンチャント）。上限は NBT の lvl（i16）の 32767
    let max = i16::MAX as i32;
    // BDS 1.26.70.3: 数が i32 に入らないと num.invalid、数でないと構文エラー（前は黙って 1 になっていた）
    let lvl = match a.peek().map(|t| t.to_string()) {
        None => 1,
        Some(t) => match t.parse::<i32>() {
            Ok(v) => {
                a.int();
                v
            }
            Err(_) if t.parse::<i64>().is_ok() => return o.err("commands.generic.num.invalid", sv![t]),
            Err(_) => return syntax(a, o),
        },
    };
    // BDS: 範囲外は num.tooBig／tooSmall と invalidLevel（%enchantment.* の名前）の 2 つ（12/8 BDS で確かめた）
    if lvl < 1 || lvl > max {
        let _ = ename;
        if lvl < 1 {
            o.err("commands.generic.num.tooSmall", sv![lvl, 1]);
        } else {
            o.err("commands.generic.num.tooBig", sv![lvl, max]);
        }
        return o.err("commands.enchant.invalidLevel", sv![format!("%enchantment.{}", ENCHANT_KEYS.get(id).unwrap_or(&"")), lvl]);
    }
    // モブの手の物にも付く。何も持たない相手は名前をまとめて先に返す。落ちている物などは何も言わない（12/22 BDS）
    let mut hands: Vec<(Ent, String, Stack)> = vec![];
    let mut empty: Vec<String> = vec![];
    for t in ts {
        let n = w.name(t);
        let held = match t {
            Ent::Player(id) => w.sessions.get(&id).and_then(|s| s.inv.main[s.inv.held_slot as usize].clone()),
            Ent::Mob(r) => w.ents.mobs.list.get(&r).and_then(|m| m.equipment.clone()),
            _ => continue,
        };
        match held {
            Some(h) => hands.push((t, n, h)),
            None => empty.push(n),
        }
    }
    if !empty.is_empty() {
        o.err("commands.enchant.noItem", sv![empty.join(", ")]);
    }
    let book = w.shared.tables.by_name("minecraft:book").map(|i| i.id);
    let ebook = w.shared.tables.by_name("minecraft:enchanted_book").map(|i| i.id);
    for (t, n, mut held) in hands {
        // 付けられない道具・もう付いているものは cantEnchant [相手の名前]（12/8 BDS で確かめた: 剣に protection → ["Cmd"]）。
            {
            let cat = super::enchant::category(&w.shared.tables, held.id);
            // 本はエンチャントの本 1 冊になる（何冊持っていても。12/22 BDS）
            let is_book = Some(held.id) == book || Some(held.id) == ebook;
            let fits = is_book || super::enchant::def(id as i32).is_none_or(|d| d.items & cat != 0);
            let have = super::enchant::list(&held);
            if !fits || have.iter().any(|&(e, _)| e == id as i32) {
                o.err("commands.enchant.cantEnchant", sv![n]);
                continue;
            }
            // 両立しない組も cantEnchant（12/22 BDS 1.26.70.3。1.26.66 では cantCombine だった）
            if have.iter().any(|e| e.0 != id as i32 && !super::enchant::compatible(e.0, id as i32)) {
                o.err("commands.enchant.cantEnchant", sv![n]);
                continue;
            }
            if let (true, Some(eb)) = (Some(held.id) == book, ebook) {
                held.id = eb;
                held.count = 1;
            }
        }
        let mut nbt = held.nbt.clone().unwrap_or_default();
        let mut list = match nbt.get("ench") {
            Some(Value::List(_, l)) => l.clone(),
            _ => vec![],
        };
        list.retain(|v| !matches!(v, Value::Compound(c) if c.int("id") == Some(id as i64)));
        list.push(Value::Compound(Compound::new().with("id", Value::Short(id as i16)).with("lvl", Value::Short(lvl as i16))));
        nbt.insert("ench", Value::List(10, list));
        held.nbt = Some(nbt);
        match t {
            Ent::Player(pid) => {
                let Some(s) = w.sessions.get_mut(&pid) else { continue };
                let slot = s.inv.held_slot as usize;
                s.inv.set(super::inventory::Inv::Main, slot, Some(held));
                s.send_inventory(w.shared);
                s.events.push(super::session::Event::Equipment);
            }
            Ent::Mob(r) => {
                let Some(m) = w.ents.mobs.list.get_mut(&r) else { continue };
                m.equipment = Some(held);
                let pk = super::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, &w.shared.tables);
                super::mobs::send_to_viewers(m, w.out, &pk);
            }
            _ => {}
        }
        o.ok("commands.enchant.success", sv![n]);
    }
}

fn replaceitem(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("block") => {
            // 入れ物のブロック（チェスト・ホッパーなど。blocks/hopper.rs の replace_slot）
            let Some(pc) = a.pos() else { return syntax(a, o) };
            let p = block_of(resolve(ctx, &pc, false));
            let (Some(slot_type), Some(slot_id)) = (a.next(), a.int()) else { return syntax(a, o) };
            if slot_type != "slot.container" {
                return syntax(a, o);
            }
            let Some((keep, st, count, shown)) = replace_item(w, a, o) else { return };
            use super::blocks::hopper::{replace_slot, ReplaceErr};
            return match replace_slot(w.sessions, w.shared, w.out, p, slot_id, st, keep) {
                Ok(()) => o.ok("commands.replaceitem.success", sv![slot_type, slot_id, count, shown]),
                Err(ReplaceErr::NoContainer) => o.err("commands.replaceitem.noContainer", sv![format!("Pos({},{},{})", p[0], p[1], p[2])]),
                Err(ReplaceErr::BadSlot(n)) => o.err("commands.replaceitem.badSlotNumber", sv![slot_id, 0, n.saturating_sub(1)]),
                // 埋まっているときの場所の名前は none（12/22 BDS）
                Err(ReplaceErr::Keep) => o.err("commands.replaceitem.failed", sv!["none", slot_id, count, shown]),
            };
        }
        Some("entity") => {}
        _ => return syntax(a, o),
    }
    let Some(all) = targets(w, ctx, a, o, false) else { return };
    let (Some(slot_type), Some(slot_id)) = (a.next(), a.int()) else { return syntax(a, o) };
    let Some((keep, st, amount, shown)) = replace_item(w, a, o) else { return };
    // 返事は、できた相手の名前をまとめて最後に 1 つ（失敗はその前に 1 人ずつ。12/22 BDS 1.26.70.3:
    // replaceitem entity @e slot.weapon.mainhand 0 apple → [slot.weapon.mainhand 0 Alice, A, Z 1 Apple]・成功数 3）
    let mut done: Vec<String> = vec![];
    for e in all {
        let name = w.name(e);
        let r = match e {
            Ent::Player(t) => replace_player(w, t, &slot_type, slot_id, st.clone(), keep),
            Ent::Mob(r) => replace_mob(w, r, &slot_type, st.clone(), keep),
            // 落ちている物・飛び道具は、手だけ成功と返す（何も起きない）。ほかの場所は何も言わない（12/22 BDS）
            _ if slot_type == "slot.weapon.mainhand" => Ok(()),
            _ => continue,
        };
        match r {
            Ok(()) => done.push(name),
            Err(ReplaceFail::Filled) => o.err("commands.replaceitem.failed", sv![slot_type, slot_id, amount, shown]),
            Err(ReplaceFail::Slot(n)) => o.err("commands.replaceitem.badSlotNumber", sv![slot_id, 0, n]),
            Err(ReplaceFail::Place) => o.err("commands.generic.exception", vec![]),
        }
    }
    if !done.is_empty() {
        o.ok("commands.replaceitem.success.entity", sv![slot_type, slot_id, done.join(", "), amount, shown]);
        o.success += done.len() as u32 - 1;
    }
}

enum ReplaceFail {
    /// keep で、もう何かある
    Filled,
    /// 番号が範囲の外（最後の番号）
    Slot(i32),
    /// その相手に無い場所
    Place,
}

/// [keep|destroy] <物> [数 1〜64] [data] [components] を読む。返すのは (keep か, 物（空気は None）, 書いた数, 返事の名前)
fn replace_item(w: &W, a: &mut Args, o: &mut Out) -> Option<(bool, Option<Stack>, i32, String)> {
    let keep = if a.eat("keep") {
        true
    } else {
        a.eat("destroy");
        false
    };
    if a.peek().is_none_or(crate::game::addon_items::hidden_in_commands) {
        syntax(a, o);
        return None;
    }
    let item = a.next()?;
    // 知らない名前は、その語を指す構文の誤り（後ろを読む前に）
    if item_name(&item) != "minecraft:air" && w.shared.tables.by_name(&item_name(&item)).is_none() {
        a.i -= 1;
        syntax(a, o);
        return None;
    }
    let amount = a.int().unwrap_or(1);
    if !ranged(amount, 1, 64, o) {
        return None;
    }
    // data は範囲を見ない（12/22 BDS: -1・32768 も成功）
    let data = a.int().unwrap_or(0).max(0) as u32;
    let comps = a.rest();
    if item_name(&item) == "minecraft:air" {
        return Some((keep, None, amount, "Air".into()));
    }
    match make_stack(w, &item, amount as u8, data, comps) {
        Ok(mut s) => {
            // 返事は書いた数のまま、渡すのは重ねられる数まで（12/22 BDS: diamond_sword 5 → 返事 5・持ち物は 1）
            s.count = (amount as u8).min(w.shared.tables.max_count(s.id).max(1));
            let shown = item_label(w, w.shared.tables.name(s.id), s.meta);
            Some((keep, Some(s), amount, shown))
        }
        Err((k, p)) => {
            o.err(&k, p);
            None
        }
    }
}

fn replace_player(w: &mut W, id: ConnId, slot_type: &str, slot_id: i32, st: Option<Stack>, keep: bool) -> Result<(), ReplaceFail> {
    use super::inventory::Inv;
    let Some(s) = w.sessions.get_mut(&id) else { return Err(ReplaceFail::Place) };
    // 手・左手・防具の 1 か所だけの場所は、番号を見ない（12/22 BDS）
    let (inv, idx, last) = match slot_type {
        "slot.weapon.mainhand" => (Inv::Main, s.inv.held_slot as i32, None),
        "slot.weapon.offhand" => (Inv::Offhand, 0, None),
        "slot.armor.head" => (Inv::Armor, 0, None),
        "slot.armor.chest" => (Inv::Armor, 1, None),
        "slot.armor.legs" => (Inv::Armor, 2, None),
        "slot.armor.feet" => (Inv::Armor, 3, None),
        // 人の体の場所には何も着かないが、BDS は成功と返す
        "slot.armor.body" => return Ok(()),
        "slot.hotbar" => (Inv::Main, slot_id, Some(8)),
        "slot.inventory" => (Inv::Main, 9 + slot_id, Some(26)),
        "slot.enderchest" => (Inv::Ender, slot_id, Some(26)),
        _ => return Err(ReplaceFail::Place),
    };
    if let Some(n) = last.filter(|n| !(0..=*n).contains(&slot_id)) {
        return Err(ReplaceFail::Slot(n));
    }
    let i = idx as usize;
    // エンダーチェストを開いている間は、窓に写したほうが正
    let inv = if inv == Inv::Ender && s.inv.ender_open { Inv::Opened } else { inv };
    // keep で埋まっていれば replaceitem.failed（12/8 BDS で確かめた）
    if keep && s.inv.get(inv, i).is_some() {
        return Err(ReplaceFail::Filled);
    }
    // 防具の枠に合わない物は着けない。成功とは返す（BDS 1.26.70.3: /replaceitem entity @a slot.armor.legs 0 stone → 成功 1・枠は空のまま。12/23）
    if inv == Inv::Armor && st.as_ref().is_some_and(|x| !super::inventory::armor_slot_ok(i, x.id, &w.shared.tables)) {
        return Ok(());
    }
    let worn = s.worn();
    s.inv.set(inv, i, st);
    s.equip_sounds(&worn, &w.shared.tables);
    s.send_inventory(w.shared);
    s.events.push(super::session::Event::Equipment);
    Ok(())
}

fn replace_mob(w: &mut W, r: u64, slot_type: &str, st: Option<Stack>, keep: bool) -> Result<(), ReplaceFail> {
    use super::mobs::armor_stand::{self as stand, Slot};
    let Some(m) = w.ents.mobs.list.get_mut(&r) else { return Err(ReplaceFail::Place) };
    // モブ（BDS で見た形）: 頭・胴・脚・足・右手・左手（番号は見ない）。それ以外の場所（slot.armor・slot.hotbar など）は generic.exception
    let slot = match slot_type {
        "slot.armor.head" => Slot::Armor(0),
        "slot.armor.chest" => Slot::Armor(1),
        "slot.armor.legs" => Slot::Armor(2),
        "slot.armor.feet" => Slot::Armor(3),
        "slot.weapon.mainhand" => Slot::Main,
        "slot.weapon.offhand" => Slot::Off,
        _ => return Err(ReplaceFail::Place),
    };
    // entity_armor_equipment_slot_mapping: その防具の場所に置く物は体の防具（馬鎧・オオカミの鎧と同じ decor）として着せる
    if matches!(slot, Slot::Armor(i) if super::mobs::bp_parts::parts(m.def()).and_then(|p| p.armor_slot).is_some_and(|n| n as usize == i as usize + 2)) {
        if keep && m.decor.is_some() {
            return Err(ReplaceFail::Filled);
        }
        m.decor = st;
        m.meta_dirty = true; // ハーネスの印（mobs/mod.rs GHAST_DRIVE）
        m.persistent = true;
        let pk = super::mobs::ride::body_packet(m, &w.shared.tables);
        super::mobs::send_to_viewers(m, w.out, &pk);
        return Ok(());
    }
    if m.stand.is_some() {
        return stand::replace(m, slot, st, keep, &w.shared.tables, w.out).map_err(|_| ReplaceFail::Filled);
    }
    match slot {
        Slot::Main => {
            if keep && m.equipment.is_some() {
                return Err(ReplaceFail::Filled);
            }
            m.equipment = st;
            m.persistent = true;
            let pk = super::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, &w.shared.tables);
            super::mobs::send_to_viewers(m, w.out, &pk);
        }
        // ほかのモブの防具（gear.rs）。落とす確率はその場所のふつうの値（拾った印は消す。Java の /item replace と同じ）
        Slot::Armor(i) => {
            let i = i as usize;
            if keep && m.slot(i).is_some() {
                return Err(ReplaceFail::Filled);
            }
            m.set_slot(i, st);
            m.gear_mut().picked &= !(1 << i);
            super::mobs::gear::refresh(m, &w.shared.tables);
            m.persistent = true;
            super::mobs::gear::send(m, w.out, &w.shared.tables);
        }
        // 左手（12/22 BDS: ゾンビの左手にも持たせられる）
        Slot::Off => {
            if keep && m.gear.as_ref().is_some_and(|g| g.off.is_some()) {
                return Err(ReplaceFail::Filled);
            }
            m.gear_mut().off = st;
            m.persistent = true;
            super::mobs::gear::send_off(m, w.out, &w.shared.tables);
        }
    }
    Ok(())
}

fn spreadplayers(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let (Some(xc), Some(zc)) = (a.rot(), a.rot()) else { return syntax(a, o) };
    let cx = if xc.kind == CoordKind::Rel { ctx.pos[0] + xc.v } else { xc.v };
    let cz = if zc.kind == CoordKind::Rel { ctx.pos[2] + zc.v } else { zc.v };
    let (Some(dist), Some(range)) = (a.float(), a.float()) else { return syntax(a, o) };
    // 間は 0 以上、広さは間 + 1 以上（12/22 BDS）
    if !ranged_f(dist, 0.0, f32::MAX, o) || !ranged_f(range, dist + 1.0, f32::MAX, o) {
        return;
    }
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let max_h = a.rot().map(|c| if c.kind == CoordKind::Rel { ctx.pos[1] + c.v } else { c.v });
    if range < dist + 1.0 && ts.len() > 1 {
        return o.err("commands.spreadplayers.failure.players", sv![ts.len(), fmt_num(cx), fmt_num(cz), fmt_num(range as f64)]);
    }
    let mut placed: Vec<[f64; 2]> = vec![];
    for &e in &ts {
        let mut spot = None;
        for _ in 0..200 {
            let x = cx + (w.rng.f32() as f64 * 2.0 - 1.0) * range as f64;
            let z = cz + (w.rng.f32() as f64 * 2.0 - 1.0) * range as f64;
            if placed.iter().all(|p| (p[0] - x).powi(2) + (p[1] - z).powi(2) >= (dist as f64).powi(2)) {
                spot = Some([x.floor() + 0.5, z.floor() + 0.5]);
                break;
            }
        }
        let Some([x, z]) = spot else {
            return o.err("commands.spreadplayers.failure.players.unsafe", sv![ts.len(), fmt_num(cx), fmt_num(cz), 200]);
        };
        // 地面の高さ（maxHeight より下で）
        let y = match w.shared.world() {
            Some(world) => {
                let (wlo, whi) = crate::world::terrain_gen::y_cur();
                let top = max_h.map(|h| h.floor() as i32).unwrap_or(whi - 1).min(whi - 1);
                (wlo..=top).rev().find(|&y| {
                    world.block_at([x.floor() as i32, y, z.floor() as i32], &w.shared.blocks, w.shared.air, w.shared.fallback_block).is_some_and(|b| b != w.shared.air)
                })
                .unwrap_or(64) as f64
                    + 1.0
            }
            None => -60.0,
        };
        placed.push([x, z]);
        w.move_to(e, [x, y, z], None);
    }
    o.ok("commands.spreadplayers.success.players", sv![ts.len(), format!("{cx:.2}"), format!("{cz:.2}")]);
}

fn recipe(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let give = match a.next().as_deref() {
        Some("give") => true,
        Some("take") => false,
        _ => return syntax(a, o),
    };
    let Some(ts) = player_targets(w, ctx, a, o, false) else { return o.err("commands.generic.player.notFound", vec![]) };
    let Some(r) = a.next() else { return syntax(a, o) };
    let all = r == "*";
    if !all && !w.shared.tables.recipes.values().any(|x| x.id == r) {
        return o.err("commands.recipes.notFound", vec![]);
    }
    let names: Vec<String> = if all { w.shared.tables.recipes.values().map(|x| x.id.clone()).collect() } else { vec![r.clone()] };
    for t in ts {
        let n = w.name(Ent::Player(t));
        let p = match (give, all) {
            (true, _) => pc::unlocked_recipes(2, &names),
            (false, true) => pc::unlocked_recipes(4, &[]),
            (false, false) => pc::unlocked_recipes(3, &names),
        };
        w.send(t, p);
        // 解放済みの記録（保存される。recipe_unlock.rs）
        if let Some(s) = w.sessions.get_mut(&t) {
            match (give, all) {
                (true, _) => s.recipes_done.extend(names.iter().cloned()),
                (false, true) => s.recipes_done.clear(),
                (false, false) => {
                    s.recipes_done.remove(&r);
                }
            }
        }
        match (give, all) {
            (true, true) => o.ok("commands.recipes.unlockedAllRecipes", sv![n]),
            (true, false) => o.ok("commands.recipes.unlockedRecipe", sv![n, r]),
            (false, true) => o.ok("commands.recipes.removedAllRecipes", sv![n]),
            (false, false) => o.ok("commands.recipes.removedRecipe", sv![n, r]),
        }
    }
}

fn tag(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let Some(act) = a.next() else { return syntax(a, o) };
    let edit = |w: &mut W, e: Ent, f: &mut dyn FnMut(&mut Vec<String>) -> bool| -> bool {
        match e {
            Ent::Player(id) => w.sessions.get_mut(&id).is_some_and(|s| f(&mut s.extra.tags)),
            Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => {
                let mut m = w.shared.ws.entity_tags.lock().unwrap();
                let v = m.entry(r).or_default();
                let ok = f(v);
                if v.is_empty() {
                    m.remove(&r);
                } else {
                    w.ents.orbs.list.mark(r);
                }
                ok
            }
        }
    };
    match act.as_str() {
        "add" | "remove" => {
            let Some(name) = a.next() else { return syntax(a, o) };
            let add = act == "add";
            let mut n = 0;
            let mut last = String::new();
            for &e in &ts {
                let ok = edit(w, e, &mut |v: &mut Vec<String>| {
                    if add {
                        if v.contains(&name) || v.len() >= 1024 {
                            return false;
                        }
                        v.push(name.clone());
                        true
                    } else {
                        let b = v.len();
                        v.retain(|x| *x != name);
                        v.len() != b
                    }
                });
                if ok {
                    n += 1;
                    last = w.name(e);
                }
            }
            match (add, n) {
                (true, 0) => o.err("commands.tag.add.failed", vec![]),
                (false, 0) => o.err("commands.tag.remove.failed", vec![]),
                (true, 1) => o.ok("commands.tag.add.success.single", sv![name, last]),
                (false, 1) => o.ok("commands.tag.remove.success.single", sv![name, last]),
                (true, _) => o.ok("commands.tag.add.success.multiple", sv![name, n]),
                (false, _) => o.ok("commands.tag.remove.success.multiple", sv![name, n]),
            }
        }
        "list" => {
            let mut all: Vec<String> = vec![];
            for &e in &ts {
                for t in w.tags(e) {
                    if !all.contains(&t) {
                        all.push(t);
                    }
                }
            }
            let joined = all.iter().map(|t| format!("§a{t}§r")).collect::<Vec<_>>().join(", ");
            if ts.len() == 1 {
                let n = w.name(ts[0]);
                if all.is_empty() { o.ok("commands.tag.list.single.empty", sv![n]) } else { o.ok("commands.tag.list.single.success", sv![n, all.len(), joined]) }
            } else if all.is_empty() {
                o.ok("commands.tag.list.multiple.empty", sv![ts.len()]);
            } else {
                o.ok("commands.tag.list.multiple.success", sv![ts.len(), all.len(), joined]);
            }
        }
        _ => {
            a.i -= 1;
            syntax(a, o)
        }
    }
}

// ---- function・schedule ----

/// 読み込んだ function（名前 → 行）。<ワールド>/behavior_packs/*/functions と <設定>/functions の *.mcfunction。
static FUNCTIONS: std::sync::RwLock<Option<std::sync::Arc<HashMap<String, Vec<String>>>>> = std::sync::RwLock::new(None);

/// tick.json の function（毎 tick 動かす）
static TICK_FUNCTIONS: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

fn functions(shared: &Shared) -> std::sync::Arc<HashMap<String, Vec<String>>> {
    if let Some(f) = FUNCTIONS.read().unwrap().as_ref() {
        return f.clone();
    }
    let f = std::sync::Arc::new(load_functions(shared));
    *FUNCTIONS.write().unwrap() = Some(f.clone());
    f
}

/// /reload: 次に使うときに読み直す
pub fn reload_functions(shared: &Shared) {
    *FUNCTIONS.write().unwrap() = None;
    let _ = functions(shared);
}

fn load_functions(shared: &Shared) -> HashMap<String, Vec<String>> {
    {
        let mut out = HashMap::new();
        let mut roots = vec![shared.config.root.join("functions")];
        if let Some(world) = shared.players_dir.parent() {
            if let Ok(rd) = std::fs::read_dir(world.join("behavior_packs")) {
                for e in rd.flatten() {
                    roots.push(e.path().join("functions"));
                }
            }
        }
        // 使っている行動パック（addon.rs。上のパックが勝つので、後ろから入れる）
        if let Some(a) = super::addon::get() {
            for p in a.packs.iter().rev() {
                let r = p.dir.join("functions");
                if !roots.contains(&r) {
                    roots.push(r);
                }
            }
        }
        // tick.json（毎 tick 動かす function）
        let mut ticks: Vec<String> = vec![];
        for root in &roots {
            let Ok(t) = std::fs::read_to_string(root.join("tick.json")) else { continue };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
            for f in v["values"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                if !ticks.iter().any(|x| x == f) {
                    ticks.push(f.to_string());
                }
            }
        }
        if !ticks.is_empty() {
            eprintln!("function: tick.json で毎 tick 動かすもの {} 個", ticks.len());
        }
        *TICK_FUNCTIONS.write().unwrap() = ticks;
        for root in roots {
            let mut stack = vec![root.clone()];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|x| x == "mcfunction") {
                        let Ok(text) = std::fs::read_to_string(&p) else { continue };
                        let name = p.strip_prefix(&root).unwrap_or(&p).with_extension("").to_string_lossy().replace('\\', "/");
                        let lines = text.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
                        out.insert(name, lines);
                    }
                }
            }
        }
        if !out.is_empty() {
            eprintln!("function: {} 個を読んだ", out.len());
        }
        out
    }
}

pub fn run_function(w: &mut W, ctx: &Ctx, name: &str, o: &mut Out) -> bool {
    let name = name.trim_matches('"');
    let fs = functions(w.shared);
    let Some(lines) = fs.get(name) else {
        o.err("commands.function.functionNameNotFound", sv![name]);
        return false;
    };
    let limit = super::world_state::rule_int(&w.shared.body.gamerules, "functioncommandlimit", 10000).max(1) as u32;
    let mut inner = Out::default();
    w.depth += 1;
    let mut n = 0;
    for l in lines {
        if w.ran >= limit {
            break;
        }
        w.ran += 1;
        crate::script::kevents_text::mark("Function");
        run_line(w, ctx, l, &mut inner);
        n += 1;
    }
    w.depth -= 1;
    o.ok("commands.function.success", sv![n]);
    true
}

fn function(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(name) = a.next() else { return syntax(a, o) };
    run_function(w, ctx, &name, o);
}

/// 予約した function（実行する tick, 名前）。
static SCHEDULE: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(Vec::new());

fn schedule(w: &mut W, a: &mut Args, o: &mut Out) {
    match a.next().as_deref() {
        Some("delay") => {}
        Some("clear") => {
            let Some(f) = a.next() else { return syntax(a, o) };
            // 無い関数は、予約より先に断る（12/22 BDS）
            if !functions(w.shared).contains_key(f.as_str()) {
                return o.err("commands.function.functionNameNotFound", sv![f]);
            }
            let mut s = SCHEDULE.lock().unwrap();
            let b = s.len();
            s.retain(|x| x.1 != f);
            let n = b - s.len();
            return if n == 0 { o.err("commands.schedule.clear.failure", sv![f]) } else { o.ok("commands.schedule.clear.success", sv![n, f]) };
        }
        // on_area_loaded add <場所…> <function>: 関数が無ければ functionNameNotFound（12/8 BDS で確かめた）。
        // karo はワールドをいつでも読めるので、次の tick に動かす（BDS は場所が読み込まれたら）
        Some("on_area_loaded") => {
            if a.eat("clear") {
                // KDS は場所を待たずに次の tick に動かすので、待っている予約は無い
                let area = a.eat("tickingarea").then(|| a.next().unwrap_or_default());
                if area.is_none() {
                    a.eat("function");
                }
                let f = a.next();
                return match (&area, &f) {
                    (_, Some(f)) if !functions(w.shared).contains_key(f.as_str()) => o.err("commands.function.functionNameNotFound", sv![f]),
                    (Some(n), _) => o.err("commands.schedule.tickingarea.clear.failure", sv![n]),
                    (None, Some(f)) => o.err("commands.schedule.clear.failure", sv![f]),
                    _ => syntax(a, o),
                };
            }
            if !a.eat("add") {
                return syntax(a, o);
            }
            let Some(f) = a.toks.last().map(|t| t.s.clone()) else { return syntax(a, o) };
            if a.left() < 2 {
                return syntax(a, o);
            }
            if !functions(w.shared).contains_key(f.as_str()) {
                return o.err("commands.function.functionNameNotFound", sv![f]);
            }
            SCHEDULE.lock().unwrap().push((w.tick + 1, f));
            return o.ok("commands.schedule.functionQueued", vec![]);
        }
        _ => return syntax(a, o),
    }
    match a.next().as_deref() {
        Some("add") => {
            let Some(f) = a.next() else { return syntax(a, o) };
            let Some(t) = a.next() else { return syntax(a, o) };
            let (num, mul) = match t.chars().last() {
                Some('t') => (&t[..t.len() - 1], 1),
                Some('s') => (&t[..t.len() - 1], 20),
                Some('d') => (&t[..t.len() - 1], 24000),
                _ => (t.as_str(), 1),
            };
            let Ok(n) = num.parse::<i64>() else { return syntax(a, o) };
            if !functions(w.shared).contains_key(f.as_str()) {
                return o.err("commands.function.functionNameNotFound", sv![f]);
            }
            if n < 0 {
                return o.err("commands.schedule.delay.negativeTime", vec![]);
            }
            let ticks = (n * mul) as u64;
            let mut s = SCHEDULE.lock().unwrap();
            if !a.eat("append") {
                s.retain(|x| x.1 != f);
            }
            s.push((w.tick + ticks, f.clone()));
            o.ok("commands.schedule.delay.functionQueued", sv![f, ticks, w.world_time() + ticks as i64]);
        }
        Some("clear") => {
            let Some(f) = a.next() else { return syntax(a, o) };
            // 無い関数は、予約より先に断る（12/22 BDS）
            if !functions(w.shared).contains_key(f.as_str()) {
                return o.err("commands.function.functionNameNotFound", sv![f]);
            }
            let mut s = SCHEDULE.lock().unwrap();
            let b = s.len();
            s.retain(|x| x.1 != f);
            let n = b - s.len();
            if n == 0 { o.err("commands.schedule.clear.failure", sv![f]) } else { o.ok("commands.schedule.clear.success", sv![n, f]) }
        }
        _ => syntax(a, o),
    }
}

/// 1 tick ごと（main から）: 予約した function・天気の移り変わり。見るのは数 1 つと短い表だけ。
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, tick: u64) {
    let due: Vec<String> = {
        let mut s = SCHEDULE.lock().unwrap();
        if s.is_empty() {
            vec![]
        } else {
            let (now, later): (Vec<_>, Vec<_>) = s.drain(..).partition(|x| x.0 <= tick);
            *s = later;
            now.into_iter().map(|x| x.1).collect()
        }
    };
    let weather_turn = {
        let mut wt = shared.ws.weather.lock().unwrap();
        if shared.body.gamerules.bool("doweathercycle") {
            wt.timer -= 1;
            wt.timer <= 0
        } else {
            false
        }
    };
    // 行動パックの queue_command・アニメーションのコマンド（mobs/custom.rs。実行者はそのモブ）
    let bp_cmds = super::mobs::custom::take_commands();
    // tick.json（初めの tick で function を読む）
    if FUNCTIONS.read().unwrap().is_none() {
        let _ = functions(shared);
    }
    let tick_fns: Vec<String> = TICK_FUNCTIONS.read().unwrap().clone();
    if due.is_empty() && !weather_turn && bp_cmds.is_empty() && tick_fns.is_empty() {
        return;
    }
    let mut w = W { sessions, shared, ents, out, rng, tick, depth: 0, ran: 0 };
    for (who, line, by) in bp_cmds {
        let (executor, pos, rot, dim, name) = match who {
            Some(super::mobs::custom::Id::M(r)) => match w.ents.mobs.list.get(&r) {
                Some(m) => (Some(Ent::Mob(r)), [m.pos[0] as f64, m.pos[1] as f64, m.pos[2] as f64], [m.yaw, m.pitch], m.dim, m.name.clone().unwrap_or_else(|| m.def().id.clone())),
                None => continue,
            },
            Some(super::mobs::custom::Id::P(p)) => match w.sessions.get(&p) {
                Some(s) => (Some(Ent::Player(p)), [s.position[0] as f64, s.position[1] as f64 - 1.62, s.position[2] as f64], [s.yaw, s.pitch], s.dim, s.identity.display_name.clone()),
                None => continue,
            },
            None => (None, [0.0; 3], [0.0; 2], 0, "Server".into()),
        };
        let ctx = Ctx { executor, pos, rot, eyes: false, level: 2, name, dim };
        let mut o = Out::default();
        let _d = super::dim::enter(dim);
        crate::script::kevents_text::mark("Entity");
        crate::script::set_direct(match (ctx.executor, by) {
            (Some(Ent::Mob(n)), Some(by)) => Some(crate::script::Direct::Npc(n, by)),
            _ => None,
        });
        run_line(&mut w, &ctx, line.trim_start_matches('/'), &mut o);
        crate::script::set_direct(None);
    }
    if !tick_fns.is_empty() {
        let spawn = shared.ws.world_spawn.lock().unwrap().map(|p| [p[0] as f64 + 0.5, p[1] as f64, p[2] as f64 + 0.5]).unwrap_or([0.0; 3]);
        let ctx = Ctx { executor: None, pos: spawn, rot: [0.0; 2], eyes: false, level: 4, name: "Server".into(), dim: 0 };
        for f in &tick_fns {
            let mut o = Out::default();
            run_function(&mut w, &ctx, f, &mut o);
        }
    }
    if due.is_empty() && !weather_turn {
        return;
    }
    if weather_turn {
        // 晴れ 0.5〜7.5 日・雨 0.5〜1 日（バニラに近い）。雨のときは 1/3 で雷
        let rain = shared.ws.weather.lock().unwrap().rain;
        if rain {
            let d = 12000 + w.rng.range(0, 168000);
            set_weather(&mut w, false, false, d);
        } else {
            let thunder = w.rng.range(0, 2) == 0;
            let d = 12000 + w.rng.range(0, 12000);
            set_weather(&mut w, true, thunder, d);
        }
    }
    let spawn = shared.ws.world_spawn.lock().unwrap().map(|p| [p[0] as f64 + 0.5, p[1] as f64, p[2] as f64 + 0.5]).unwrap_or([shared.spawn[0] as f64, shared.spawn[1] as f64 - 1.62, shared.spawn[2] as f64]);
    for f in due {
        let ctx = Ctx { executor: None, pos: spawn, rot: [0.0; 2], eyes: false, level: 4, name: "Server".into(), dim: 0 };
        let mut o = Out::default();
        run_function(&mut w, &ctx, &f, &mut o);
    }
}

/// 入ってきた人へ: スコアボードの表示と、objective の補完。
pub fn on_join(sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    for p in super::cmd_score::join_packets(sessions, shared) {
        out.push(id, p);
    }
}

// ---- effect・damage（体の仕組みは survival.rs / effects.rs） ----

/// 効果の番号 → 表示の翻訳キー（en_US.lang の potion.*）。
fn effect_key(id: i32) -> &'static str {
    use super::effects as e;
    match id {
        e::SPEED => "potion.moveSpeed",
        e::SLOWNESS => "potion.moveSlowdown",
        e::HASTE => "potion.digSpeed",
        e::MINING_FATIGUE => "potion.digSlowDown",
        e::STRENGTH => "potion.damageBoost",
        e::INSTANT_HEALTH => "potion.heal",
        e::INSTANT_DAMAGE => "potion.harm",
        e::JUMP_BOOST => "potion.jump",
        e::NAUSEA => "potion.confusion",
        e::REGENERATION => "potion.regeneration",
        e::RESISTANCE => "potion.resistance",
        e::FIRE_RESISTANCE => "potion.fireResistance",
        e::WATER_BREATHING => "potion.waterBreathing",
        e::INVISIBILITY => "potion.invisibility",
        e::BLINDNESS => "potion.blindness",
        e::NIGHT_VISION => "potion.nightVision",
        e::HUNGER => "potion.hunger",
        e::WEAKNESS => "potion.weakness",
        e::POISON | e::FATAL_POISON => "potion.poison",
        e::WITHER => "potion.wither",
        e::HEALTH_BOOST => "potion.healthBoost",
        e::ABSORPTION => "potion.absorption",
        e::SATURATION => "potion.saturation",
        e::LEVITATION => "potion.levitation",
        e::CONDUIT_POWER => "potion.conduitPower",
        e::SLOW_FALLING => "potion.slowFalling",
        e::DARKNESS => "effect.darkness",
        e::BAD_OMEN => "effect.badOmen",
        e::VILLAGE_HERO => "effect.villageHero",
        e::TRIAL_OMEN => "effect.trial_omen",
        e::WIND_CHARGED => "effect.wind_charged",
        e::WEAVING => "effect.weaving",
        e::OOZING => "effect.oozing",
        e::INFESTED => "effect.infested",
        e::RAID_OMEN => "effect.raid_omen",
        e::FREEZING => "effect.freezing",
        _ => "potion.empty",
    }
}

/// /effect <対象> clear [効果] | <対象> <効果> [秒] [強さ] [粒を隠す] | <対象> <効果> infinite [強さ] [粒を隠す]
fn effect(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let Some(what) = a.next() else { return syntax(a, o) };
    if what == "clear" {
        let one = match a.next() {
            Some(n) => match super::effects::id_of(&n).filter(|_| !n.contains(':')) {
                Some(id) => Some(id),
                None => {
                    a.i -= 1;
                    return syntax(a, o);
                }
            },
            None => None,
        };
        // 全部消した相手は、最後に名前をまとめて返す（12/22 BDS: [A, Z]・2）
        let mut all_ok: Vec<String> = vec![];
        for e in ts {
            let name = w.name(e);
            if let Ent::Mob(r) = e {
                let Some(m) = w.ents.mobs.list.get_mut(&r) else { continue };
                let ids: Vec<i32> = match one {
                    Some(x) => vec![x],
                    None => m.effects.list.iter().map(|x| x.id).collect(),
                };
                let mut any = false;
                for x in ids {
                    any |= m.remove_effect(x, w.out);
                }
                match (one, any) {
                    (Some(x), true) => o.ok("commands.effect.success.removed", sv![format!("%{}", effect_key(x)), name]),
                    (Some(x), false) => o.err("commands.effect.failure.notActive", sv![format!("%{}", effect_key(x)), name]),
                    (None, true) => all_ok.push(name),
                    (None, false) => o.err("commands.effect.failure.notActive.all", sv![name]),
                }
                continue;
            }
            // 落ちている物などは、消すときは何も言わない（12/22 BDS）
            let Ent::Player(id) = e else { continue };
            let s = w.sessions.get_mut(&id).unwrap();
            match one {
                Some(eid) => {
                    if s.remove_effect(eid) {
                        o.ok("commands.effect.success.removed", sv![format!("%{}", effect_key(eid)), name]);
                    } else {
                        o.err("commands.effect.failure.notActive", sv![format!("%{}", effect_key(eid)), name]);
                    }
                }
                None => {
                    if s.body.effects.list.is_empty() {
                        o.err("commands.effect.failure.notActive.all", sv![name]);
                    } else {
                        s.clear_effects();
                        all_ok.push(name);
                    }
                }
            }
        }
        if !all_ok.is_empty() {
            o.ok("commands.effect.success.removed.all", sv![all_ok.join(", ")]);
            o.success += all_ok.len() as u32 - 1;
        }
        return;
    }
    // 知らない名前・minecraft: 付きは構文の誤り（12/22 BDS）
    let Some(eid) = super::effects::id_of(&what).filter(|_| !what.contains(':')) else {
        a.i -= 1;
        return syntax(a, o);
    };
    // 秒（既定 30・最大 1000000）か infinite
    let secs: Option<i32> = if a.eat("infinite") {
        None
    } else if a.peek().is_some() {
        match a.int() {
            // 長すぎる秒は 1000000 に縮める（12/8 BDS で確かめた）
            Some(n) if n >= 0 => Some(n.min(1_000_000)),
            Some(n) => return o.err("commands.generic.num.tooSmall", sv![n, 0]),
            None => return syntax(a, o),
        }
    } else {
        Some(30)
    };
    let amp = if a.peek().is_some() {
        match a.int() {
            Some(n) if (0..=255).contains(&n) => n,
            Some(n) if n > 255 => return o.err("commands.generic.num.tooBig", sv![n, 255]),
            Some(n) => return o.err("commands.generic.num.tooSmall", sv![n, 0]),
            None => return syntax(a, o),
        }
    } else {
        0
    };
    let hide = if a.peek().is_some() {
        match a.boolean() {
            Some(b) => b,
            None => return syntax(a, o),
        }
    } else {
        false
    };
    if !a.done() {
        return syntax(a, o);
    }
    let key = format!("%{}", effect_key(eid));
    // 瞬間の効果の数は tick として受ける（20 で割った秒を返す: 省略 = 30 → 1・5 → 0。12/22 BDS）
    let shown = |n: i32| if super::effects::is_instant(eid) { n / 20 } else { n };
    let mut not_mob: Vec<String> = vec![];
    for e in ts {
        let name = w.name(e);
        if let Ent::Mob(r) = e {
            let Some(m) = w.ents.mobs.list.get_mut(&r) else { continue };
            let m_dead = m.dead.is_some();
            let ok = match secs {
                Some(0) => m.remove_effect(eid, w.out),
                // /effect は今の効果より弱く・短くても上書きする（12/8 BDS で確かめた）
                Some(n) => m.add_effect(eid, amp, n * 20, !hide, w.out) || (m.remove_effect(eid, w.out) && m.add_effect(eid, amp, n * 20, !hide, w.out)),
                None => m.add_effect(eid, amp, -1, !hide, w.out) || (m.remove_effect(eid, w.out) && m.add_effect(eid, amp, -1, !hide, w.out)),
            };
            match (secs, ok) {
                // 0 秒は、付いていなくても「外した」（12/22 BDS）。効かない相手（ゾンビに毒）でも成功と返す
                (Some(0), _) => o.ok("commands.effect.success.removed", sv![key, name]),
                (Some(n), false) if !m_dead => o.ok("commands.effect.success", sv![key, amp, name, shown(n)]),
                (_, false) => o.err("commands.effect.failure.notActive", sv![key, name]),
                (Some(n), true) => o.ok("commands.effect.success", sv![key, amp, name, shown(n)]),
                (None, true) => o.ok("commands.effect.success.infinite", sv![key, amp, name]),
            }
            continue;
        }
        let Ent::Player(id) = e else {
            not_mob.push(name);
            continue;
        };
        let s = w.sessions.get_mut(&id).unwrap();
        match secs {
            // 0 秒はその効果を消す（BDS と同じ。付いていなくても成功。12/22）
            Some(0) => {
                s.remove_effect(eid);
                o.ok("commands.effect.success.removed", sv![key, name]);
            }
            Some(n) => {
                // /effect は今の効果より弱く・短くても上書きする。瞬間の効果の秒は 0 と返す（12/8 BDS で確かめた）
                if s.add_effect(eid, amp, n * 20, !hide) || (!s.dead && s.remove_effect(eid) && s.add_effect(eid, amp, n * 20, !hide)) {
                    o.ok("commands.effect.success", sv![key, amp, name, shown(n)]);
                } else {
                    o.err("commands.effect.failure.notActive", sv![key, name]);
                }
            }
            None => {
                if s.add_effect(eid, amp, -1, !hide) || (!s.dead && s.remove_effect(eid) && s.add_effect(eid, amp, -1, !hide)) {
                    o.ok("commands.effect.success.infinite", sv![key, amp, name]);
                } else {
                    o.err("commands.effect.failure.notActive", sv![key, name]);
                }
            }
        }
    }
    // モブでない相手は最後にまとめて（12/22 BDS）
    if !not_mob.is_empty() {
        o.err("commands.effect.failure.notAMob", sv![not_mob.join(", ")]);
    }
}

/// DamageCause（commands.json の enum）→ 死因の翻訳キーと、火か。
/// /damage の cause のうち、モブの damage_sensor に渡す名前
const MOB_CAUSES: &[&str] = &[
    "lava", "fire", "fire_tick", "magma", "fall", "drowning", "void", "magic", "starve", "suffocation", "contact", "wither", "freezing", "lightning", "entity_explosion",
    "block_explosion", "anvil", "falling_block", "fireworks", "thorns", "projectile", "entity_attack", "mace_smash", "override", "self_destruct",
];

pub fn damage_cause(c: &str) -> Option<(&'static str, bool)> {
    Some(match c {
        "lava" => ("death.attack.lava", true),
        "fire" | "campfire" | "soul_campfire" => ("death.attack.inFire", true),
        "fire_tick" => ("death.attack.onFire", true),
        "magma" => ("death.attack.magma", true),
        "fall" => ("death.attack.fall", false),
        "drowning" => ("death.attack.drown", false),
        "void" => ("death.attack.outOfWorld", false),
        "magic" => ("death.attack.magic", false),
        "starve" => ("death.attack.starve", false),
        "suffocation" => ("death.attack.inWall", false),
        "contact" => ("death.attack.cactus", false),
        "wither" => ("death.attack.wither", false),
        "freezing" | "temperature" => ("death.attack.freeze", false),
        "lightning" => ("death.attack.lightningBolt", false),
        "entity_explosion" | "block_explosion" => ("death.attack.explosion", false),
        "anvil" => ("death.attack.anvil", false),
        "falling_block" => ("death.attack.fallingBlock", false),
        "fireworks" => ("death.attack.fireworks", false),
        "thorns" => ("death.attack.thorns", false),
        "fly_into_wall" => ("death.attack.flyIntoWall", false),
        "stalactite" => ("death.attack.stalactite", false),
        "stalagmite" => ("death.attack.stalagmite", false),
        "sonic_boom" => ("death.attack.sonicBoom", false),
        "projectile" => ("death.attack.arrow", false),
        "entity_attack" | "ram_attack" | "mace_smash" | "charging" => ("death.attack.mob", false),
        "piston" | "none" | "override" | "self_destruct" => ("death.attack.generic", false),
        _ => return None,
    })
}

/// /damage <対象> <量> [原因] [entity <与えた者>]
fn damage(w: &mut W, ctx: &Ctx, a: &mut Args, o: &mut Out) {
    let Some(ts) = targets(w, ctx, a, o, false) else { return };
    let amount = match a.int() {
        Some(n) if n >= 0 => n,
        // 負の数は num.tooSmall（12/8 BDS で確かめた）
        Some(n) => return o.err("commands.generic.num.tooSmall", sv![n, 0]),
        None => return syntax(a, o),
    };
    let mut cause: &'static str = "none";
    // 防具で減る原因（BDS 1.26.66 で鉄の防具を着て /damage 10 を受けて測った。減らない: fall・magic・fire_tick・drowning・starve・wither・
    // freezing・fly_into_wall・sonic_boom・override・void。原因なしは減る）
    let (mut armour, mut resisted) = (true, true);
    let (key, fire) = match a.next() {
        Some(c) => match damage_cause(&c) {
            Some(k) => {
                // モブの damage_sensor と比べる名前（BDS の cause）
                cause = MOB_CAUSES.iter().find(|x| **x == c.as_str()).copied().unwrap_or("none");
                armour = super::survival::cause_armour(&c);
                resisted = super::survival::cause_resisted(&c);
                k
            }
            None => {
                a.i -= 1;
                return syntax(a, o);
            }
        },
        None => ("death.attack.generic", false),
    };
    let mut attacker = None;
    let mut by_player = None;
    let mut from = None;
    if a.eat("entity") {
        let Some(src) = targets(w, ctx, a, o, false) else { return };
        if src.len() != 1 {
            return o.err("commands.damage.tooManySources", vec![]);
        }
        attacker = Some(w.name(src[0]));
        // 殴った相手の位置から押す（BDS の /damage ... entity <相手> はノックバックがある。gt-join bpcap で確かめた）
        if let Some(f) = w.feet(src[0]) {
            let eye = if matches!(src[0], Ent::Player(_)) { 1.62 } else { 0.0 };
            from = Some([f[0] as f32, f[1] as f32 + eye, f[2] as f32]);
        }
        if let Ent::Player(p) = src[0] {
            by_player = Some((p, 0));
        }
    }
    if !a.done() {
        return syntax(a, o);
    }
    // BDS 1.26.70.3 は相手が何体でも返事は 1 通で、名前を並べる。12/12 アドオンのモブ 6 体ずつで確かめた。
    // 効いた物と効かなかった物が混ざったときの形は未確認（効いた物だけを success で返す）
    let (mut okn, mut ngn) = (Vec::new(), Vec::new());
    for e in ts {
        let name = w.name(e);
        if let Ent::Mob(r) = e {
            // モブ: 体力を減らす（0 になれば次の tick に死ぬ。ドロップあり）
            // 殴った人がプレイヤーなら、プレイヤーが倒した扱い（ドロップ・経験値・隊長の瓶）
            let hit = super::mobs::Hit { player: by_player, fire, from, kb: 0.0, cause };
            // 相手を書かない /damage は防具立てに効かない（12/22 BDS: failed）
            let is_stand = w.ents.mobs.list.get(&r).is_some_and(|m| m.stand.is_some());
            if is_stand && attacker.is_none() {
                ngn.push(name);
                continue;
            }
            let stand = is_stand;
            // 殴られた直後の無敵（10 tick）で減らなくても BDS は success（12/8 BDS で続けて打って確かめた）
            let cooling = w.ents.mobs.list.get(&r).is_some_and(|m| m.dead.is_none() && m.age < m.immune_until && amount > 0);
            let dealt = w.ents.mobs.list.get_mut(&r).map(|m| m.hurt(amount as f32, &hit, w.out)).unwrap_or(0.0);
            // 殴った人がクリエイティブなら、乗り物は 1 回で壊れて何も落とさない
            if by_player.is_some_and(|(p, _)| w.sessions.get(&p).is_some_and(|s| s.game_mode == 1)) {
                if let Some(m) = w.ents.mobs.list.get_mut(&r) {
                    super::mobs::creative_break(m);
                }
            }
            // 防具立ては体力が減らない（揺れる・壊れる）が、BDS は success を返す（entity_attack で確かめた）
            // 0 の傷も success（12/22 BDS。ゾンビ）
            if dealt > 0.0 || stand || cooling || amount == 0 {
                okn.push(name);
            } else {
                ngn.push(name);
            }
            continue;
        }
        let Ent::Player(id) = e else {
            ngn.push(name);
            continue;
        };
        let s = w.sessions.get_mut(&id).unwrap();
        // 殴った人が居れば、殴られた形（death.attack.player・防具で減る）
        let src = match &attacker {
            Some(n) if key == "death.attack.mob" || key == "death.attack.generic" => super::survival::Source::player(n),
            Some(n) => super::survival::Source { attacker: Some(n.clone()), ..super::survival::Source::new(key, armour, resisted, fire) },
            None => super::survival::Source::new(key, armour, resisted, fire),
        };
        if super::survival::hurt(s, w.shared, amount as f32, src) > 0.0 {
            okn.push(name);
        } else {
            ngn.push(name);
        }
    }
    if !okn.is_empty() {
        o.ok("commands.damage.success", sv![okn.join(", ")]);
        o.success += okn.len() as u32 - 1;
    } else if !ngn.is_empty() {
        o.err("commands.damage.failed", sv![ngn.join(", ")]);
    }
}
