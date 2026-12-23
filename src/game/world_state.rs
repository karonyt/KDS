//! ワールド全体の状態（天気・スコアボード・出現地点・人数の上限・保存の止め・止める合図）と、
//! プレイヤーごとの付け足し（タグ・出現地点・霧）。
//! コマンドが書き、ほかの仕組み（体力・天気・時刻）が `Shared.ws` / `Session.extra` から読む。
//! ワールドの分は <ワールド>/karo-state.json、プレイヤーの分はプレイヤーのデータ（NBT）に保存する。

use crate::proto::io::Reader;
use crate::proto::nbt::{Compound, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

// ---- ゲームルール ----
// 値の置き場は survival.rs の GameRuleValues（Shared.body.gamerules）。ここは BDS の名前と既定値だけ。

use super::survival::RuleValue;

/// BDS が入室時に送る GameRulesChanged にある全部のルールと既定値（名前は BDS の書き方: keepInventory など）。
pub fn bds_rules() -> &'static [(String, RuleValue)] {
    static R: std::sync::OnceLock<Vec<(String, RuleValue)>> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        let body = &crate::data::vanilla().bds[&72];
        let mut r = Reader::new(body);
        let mut list = vec![];
        let res: crate::proto::io::Result<()> = (|| {
            let n = r.varu32()?;
            for _ in 0..n {
                let name = r.string()?;
                let _editable = r.bool()?;
                let value = match r.varu32()? {
                    1 => RuleValue::Bool(r.bool()?),
                    2 => RuleValue::Int(r.u32()? as i32),
                    3 => RuleValue::Int(r.f32()? as i32),
                    _ => continue,
                };
                list.push((name, value));
            }
            Ok(())
        })();
        if let Err(e) = res {
            eprintln!("ゲームルールの既定値を読めない: {e}");
        }
        list
    })
}

/// BDS の書き方の名前（無ければ小文字のまま）。
pub fn rule_canonical(name: &str) -> String {
    bds_rules().iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(k, _)| k.clone()).unwrap_or_else(|| name.to_ascii_lowercase())
}

pub fn rule_text(v: RuleValue) -> String {
    match v {
        RuleValue::Bool(b) => b.to_string(),
        RuleValue::Int(i) => i.to_string(),
    }
}

/// 1 つのルールだけの GameRulesChanged。
pub fn rule_packet(name: &str, v: RuleValue) -> Vec<u8> {
    crate::proto::packets::packet(72, |w| {
        w.varu32(1).string(&rule_canonical(name)).bool(false);
        match v {
            RuleValue::Bool(b) => {
                w.varu32(1).bool(b);
            }
            RuleValue::Int(i) => {
                w.varu32(2).u32(i as u32);
            }
        }
    })
}

/// 数のルール（無ければ既定値）。
pub fn rule_int(rules: &super::survival::GameRuleValues, name: &str, default: i32) -> i32 {
    match rules.get(name) {
        Some(RuleValue::Int(i)) => i,
        _ => default,
    }
}

// ---- 天気 ----

#[derive(Clone, Debug, Default)]
pub struct Weather {
    pub rain: bool,
    pub thunder: bool,
    /// 次に変わるまでの tick（doWeatherCycle のときだけ減る）
    pub timer: i32,
}

impl Weather {
    /// 入室時・変わったときに送る LevelEvent（3001 雨・3002 雷・3003 雨やむ・3004 雷やむ）。 強さは 65535（BDS 1.26.70.3 の /weather 12/23・bp/KaroWx。前は 30000 で、雨が半分以下の強さだった）
    pub fn packets(&self) -> Vec<Vec<u8>> {
        let ev = |id: i32, data: i32| crate::proto::packets::level_event(id, [0.0; 3], data);
        vec![if self.rain { ev(3001, 65535) } else { ev(3003, 0) }, if self.thunder { ev(3002, 65535) } else { ev(3004, 0) }]
    }
}

// ---- スコアボード ----

#[derive(Clone, Debug)]
pub struct Objective {
    pub name: String,
    pub display: String,
    pub criteria: String,
    /// 参加者 → 点（参加者はプレイヤーの名前・偽プレイヤーの名前・"#<エンティティ番号>"）
    pub scores: BTreeMap<String, i32>,
}

#[derive(Clone, Debug, Default)]
pub struct Scoreboard {
    pub objectives: Vec<Objective>,
    /// 表示の場所（list・sidebar・belowname）→ (objective, 並び 0 昇順/1 降順)
    pub display: BTreeMap<String, (String, i32)>,
    /// 参加者 → SetScore の entry id
    pub ids: HashMap<String, i64>,
    pub next_id: i64,
}

impl Scoreboard {
    pub fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.iter().find(|o| o.name == name)
    }
    pub fn objective_mut(&mut self, name: &str) -> Option<&mut Objective> {
        self.objectives.iter_mut().find(|o| o.name == name)
    }
    pub fn entry_id(&mut self, who: &str) -> i64 {
        if let Some(&i) = self.ids.get(who) {
            return i;
        }
        self.next_id += 1;
        self.ids.insert(who.to_string(), self.next_id);
        self.next_id
    }
    /// その objective が表示されている場所があるか。
    pub fn shown(&self, obj: &str) -> bool {
        self.display.values().any(|(o, _)| o == obj)
    }
}

// ---- ワールド全体 ----

/// 配った物の番号（runtime id）の上。karo-state.json の "next_eid" に書き、次の起動はこれより上から数える
/// （保存したモブを前と同じ番号で読み戻すため。mobs の reuse_rid。12/8）
pub static EID_HIGH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// 読んだ karo-state.json の "next_eid"（無ければ 0）
pub static EID_LOADED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub struct WorldState {
    pub weather: Mutex<Weather>,
    pub scoreboard: Mutex<Scoreboard>,
    /// /setworldspawn で決めた出現地点（無ければ level.dat の地点）
    pub world_spawn: Mutex<Option<[i32; 3]>>,
    /// /setmaxplayers（server.properties の max-players から始まる）
    pub max_players: AtomicUsize,
    /// /save hold 中は自動保存しない
    pub save_hold: AtomicBool,
    /// /save hold の写しの用意: 0 なし・1 保存の途中（保存のスレッドが書いている）・2 写してよい・3 失敗
    pub hold_state: std::sync::atomic::AtomicU8,
    /// 写してよくなったときのファイルの一覧（ワールドのフォルダ名から始まる相対パス・長さ）
    pub hold_files: Mutex<Vec<(String, u64)>>,
    /// /stop で立てる（main が見て、保存して止める）
    pub stop: AtomicBool,
    /// プレイヤー以外のエンティティのタグ（runtime id → タグ）
    pub entity_tags: Mutex<HashMap<u64, Vec<String>>>,
    /// 保存が要るか
    pub dirty: AtomicBool,
    path: Mutex<Option<PathBuf>>,
    /// /tickingarea（人がいなくても動かすチャンク）
    pub ticking_areas: Mutex<Vec<TickingArea>>,
    /// ticking_areas の全部のチャンク（変わったら作り直す。毎 tick 見るのはこちら）
    /// 次元ごと（0 地上・1 ネザー・2 エンド。12/7 からネザー・エンドの /tickingarea も動く）
    pub ticking_chunks: [std::sync::RwLock<std::collections::HashSet<(i32, i32)>>; crate::game::dim::SLOTS],
    /// tick_world のモブ（ゲート・国のコア）がいるチャンク → 半径（次元ごと。mobs が 1 秒ごとに直す。karo-state.json に保存し、
    /// 起動したときにそのモブのチャンクを読み込んでおく＝BDS がエンティティの ticking area を世界に保存するのと同じ）。
    /// ticking_chunks は /tickingarea と、これを半径で広げたものを合わせたもの
    pub ent_ticking: [std::sync::Mutex<std::collections::HashMap<(i32, i32), i32>>; crate::game::dim::SLOTS],
    /// /mobevent（名前 → 有効か）
    pub mob_events: Mutex<std::collections::BTreeMap<String, bool>>,
    /// エンダードラゴン戦の記録（mobs/dragon.rs）
    pub end_fight: Mutex<EndFightSave>,
    /// 続いている襲撃（mobs/raid.rs が 5 秒ごとに写す。karo-state.json の "raids"）
    pub raids: Mutex<serde_json::Value>,
}

/// エンダードラゴン戦で残すもの（karo-state.json の "end_fight"）
#[derive(Clone, Debug)]
pub struct EndFightSave {
    /// 一度でも倒した（出口ゲートが開いている・次から経験値 500・卵なし）
    pub killed: bool,
    /// 戦いの途中か（ドラゴンがいる）
    pub active: bool,
    /// 開けたエンドゲートウェイの数（20 まで）
    pub gateways: u32,
    /// 柱の上の水晶が残っているか（柱の番号のビット）
    pub crystals: u16,
    /// 戦いの途中のドラゴンの体力（0 = 満タンから）
    pub dragon_hp: f32,
}

impl Default for EndFightSave {
    fn default() -> Self {
        Self { killed: false, active: false, gateways: 0, crystals: 0x3ff, dragon_hp: 0.0 }
    }
}

/// /tickingarea の 1 つ（チャンク座標。円は中心と半径）
#[derive(Clone, Debug)]
pub struct TickingArea {
    pub name: String,
    pub dim: i32,
    pub from: (i32, i32),
    pub to: (i32, i32),
    /// Some(半径) なら円
    pub circle: Option<i32>,
    pub preload: bool,
}

impl TickingArea {
    pub fn chunks(&self) -> Vec<(i32, i32)> {
        let mut v = vec![];
        match self.circle {
            Some(r) => {
                let (cx, cz) = self.from;
                for dx in -r..=r {
                    for dz in -r..=r {
                        if dx * dx + dz * dz <= r * r {
                            v.push((cx + dx, cz + dz));
                        }
                    }
                }
            }
            None => {
                for x in self.from.0.min(self.to.0)..=self.from.0.max(self.to.0) {
                    for z in self.from.1.min(self.to.1)..=self.from.1.max(self.to.1) {
                        v.push((x, z));
                    }
                }
            }
        }
        v
    }
    pub fn contains(&self, c: (i32, i32)) -> bool {
        match self.circle {
            Some(r) => (c.0 - self.from.0).pow(2) + (c.1 - self.from.1).pow(2) <= r * r,
            None => (self.from.0.min(self.to.0)..=self.from.0.max(self.to.0)).contains(&c.0) && (self.from.1.min(self.to.1)..=self.from.1.max(self.to.1)).contains(&c.1),
        }
    }
}

impl WorldState {
    pub fn new(max_players: usize) -> Self {
        Self {
            weather: Mutex::new(Weather { timer: 24000, ..Default::default() }),
            scoreboard: Mutex::new(Scoreboard::default()),
            world_spawn: Mutex::new(None),
            max_players: AtomicUsize::new(max_players),
            save_hold: AtomicBool::new(false),
            hold_state: std::sync::atomic::AtomicU8::new(0),
            hold_files: Mutex::new(vec![]),
            stop: AtomicBool::new(false),
            entity_tags: Mutex::new(HashMap::new()),
            dirty: AtomicBool::new(false),
            path: Mutex::new(None),
            ticking_areas: Mutex::new(vec![]),
            ticking_chunks: Default::default(),
            ent_ticking: Default::default(),
            mob_events: Default::default(),
            end_fight: Default::default(),
            raids: Mutex::new(serde_json::Value::Array(vec![])),
        }
    }

    /// ticking_areas を変えたら呼ぶ（チャンクの一覧を作り直して、保存の印）
    pub fn ticking_changed(&self) {
        self.rebuild_ticking();
        self.mark_dirty();
    }

    fn rebuild_ticking(&self) {
        let areas = self.ticking_areas.lock().unwrap();
        for (d, slot) in self.ticking_chunks.iter().enumerate() {
            let mut set: std::collections::HashSet<(i32, i32)> = areas.iter().filter(|a| crate::game::dim::idx(a.dim) == d).flat_map(|a| a.chunks()).collect();
            for (&(cx, cz), &r) in self.ent_ticking[d].lock().unwrap().iter() {
                for x in cx - r..=cx + r {
                    for z in cz - r..=cz + r {
                        set.insert((x, z));
                    }
                }
            }
            *slot.write().unwrap() = set;
        }
    }

    /// tick_world のモブのいる所を直す。present = 今読み込んでいる tick_world のモブのチャンク → 半径。
    /// 覚えている所のうち、チャンクが読み込まれていて（loaded）モブがもういない所は消す（読み込んでいない所は残す）
    pub fn update_entity_ticking(&self, dim: i32, present: &std::collections::HashMap<(i32, i32), i32>, loaded: impl Fn((i32, i32)) -> bool) {
        let d = crate::game::dim::idx(dim);
        let changed = {
            let mut g = self.ent_ticking[d].lock().unwrap();
            let before = g.clone();
            g.retain(|c, _| present.contains_key(c) || !loaded(*c));
            for (c, r) in present {
                g.insert(*c, *r);
            }
            *g != before
        };
        if changed {
            self.rebuild_ticking();
            self.mark_dirty();
        }
    }

    /// そのチャンクは今の次元（dim::current）の /tickingarea の中か（ブロックの更新・モブ・コマンドブロックが見る）
    pub fn in_ticking_area(&self, c: (i32, i32)) -> bool {
        self.in_ticking_area_in(crate::game::dim::current(), c)
    }

    /// その次元のそのチャンクは /tickingarea の中か
    pub fn in_ticking_area_in(&self, dim: i32, c: (i32, i32)) -> bool {
        let t = self.ticking_chunks[crate::game::dim::idx(dim)].read().unwrap();
        !t.is_empty() && t.contains(&c)
    }

    /// その次元の /tickingarea のチャンク
    pub fn ticking_in(&self, dim: i32) -> std::sync::RwLockReadGuard<'_, std::collections::HashSet<(i32, i32)>> {
        self.ticking_chunks[crate::game::dim::idx(dim)].read().unwrap()
    }

    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// <ワールド>/karo-state.json を読む（無ければ既定のまま）。ゲームルール・難しさは body（survival.rs）へ入れる。
    /// 保存してあった時刻があれば返す。
    pub fn load(&self, world_root: &std::path::Path, body: &super::survival::BodyShared) -> Option<i64> {
        let path = world_root.join("karo-state.json");
        *self.path.lock().unwrap() = Some(path.clone());
        let Ok(text) = std::fs::read_to_string(&path) else { return None };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&text) else {
            eprintln!("{} を読めない（JSON でない）", path.display());
            EID_LOADED.store(0, Ordering::Relaxed);
            return None;
        };
        if let Some(m) = j["gamerules"].as_object() {
            for (k, v) in m {
                let val = match v {
                    serde_json::Value::Bool(b) => RuleValue::Bool(*b),
                    serde_json::Value::Number(n) => RuleValue::Int(n.as_f64().unwrap_or(0.0) as i32),
                    _ => continue,
                };
                body.gamerules.set(k, val);
            }
        }
        {
            let mut w = self.weather.lock().unwrap();
            w.rain = j["weather"]["rain"].as_bool().unwrap_or(false);
            w.thunder = j["weather"]["thunder"].as_bool().unwrap_or(false);
            w.timer = j["weather"]["timer"].as_i64().unwrap_or(24000) as i32;
        }
        if let Some(d) = j["difficulty"].as_i64() {
            body.difficulty.store(d as i32, Ordering::Relaxed);
        }
        if let Some(a) = j["spawn"].as_array() {
            if a.len() == 3 {
                *self.world_spawn.lock().unwrap() = Some([a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32, a[2].as_i64().unwrap_or(0) as i32]);
            }
        }
        let mut sb = self.scoreboard.lock().unwrap();
        if let Some(objs) = j["scoreboard"]["objectives"].as_array() {
            for o in objs {
                let mut scores = BTreeMap::new();
                if let Some(s) = o["scores"].as_object() {
                    for (k, v) in s {
                        scores.insert(k.clone(), v.as_i64().unwrap_or(0) as i32);
                    }
                }
                sb.objectives.push(Objective {
                    name: o["name"].as_str().unwrap_or("").to_string(),
                    display: o["display"].as_str().unwrap_or("").to_string(),
                    criteria: o["criteria"].as_str().unwrap_or("dummy").to_string(),
                    scores,
                });
            }
        }
        if let Some(d) = j["scoreboard"]["display"].as_object() {
            for (slot, v) in d {
                if let (Some(o), Some(s)) = (v[0].as_str(), v[1].as_i64()) {
                    sb.display.insert(slot.clone(), (o.to_string(), s as i32));
                }
            }
        }
        drop(sb);
        if let Some(list) = j["ticking_areas"].as_array() {
            let mut v = self.ticking_areas.lock().unwrap();
            for a in list {
                let p = |k: &str| a[k].as_array().map(|x| (x[0].as_i64().unwrap_or(0) as i32, x[1].as_i64().unwrap_or(0) as i32)).unwrap_or((0, 0));
                v.push(TickingArea {
                    name: a["name"].as_str().unwrap_or("").to_string(),
                    dim: a["dim"].as_i64().unwrap_or(0) as i32,
                    from: p("from"),
                    to: p("to"),
                    circle: a["radius"].as_i64().map(|r| r as i32),
                    preload: a["preload"].as_bool().unwrap_or(false),
                });
            }
        }
        if let Some(m) = j["mob_events"].as_object() {
            let mut me = self.mob_events.lock().unwrap();
            for (k, v) in m {
                if let Some(b) = v.as_bool() {
                    me.insert(k.clone(), b);
                }
            }
        }
        if let Some(e) = j["end_fight"].as_object() {
            let mut f = self.end_fight.lock().unwrap();
            f.killed = e.get("killed").and_then(|v| v.as_bool()).unwrap_or(false);
            f.active = e.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            f.gateways = e.get("gateways").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            f.crystals = e.get("crystals").and_then(|v| v.as_u64()).unwrap_or(0x3ff) as u16;
            f.dragon_hp = e.get("dragon_hp").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
        }
        if j["raids"].is_array() {
            *self.raids.lock().unwrap() = j["raids"].clone();
        }
        if let Some(m) = j["entity_ticking"].as_object() {
            for (k, list) in m {
                let Ok(dim) = k.parse::<i32>() else { continue };
                let mut g = self.ent_ticking[crate::game::dim::idx(dim)].lock().unwrap();
                for e in list.as_array().into_iter().flatten() {
                    if let (Some(x), Some(z), Some(r)) = (e[0].as_i64(), e[1].as_i64(), e[2].as_i64()) {
                        g.insert((x as i32, z as i32), r as i32);
                    }
                }
            }
        }
        if !self.ticking_areas.lock().unwrap().is_empty() || self.ent_ticking.iter().any(|g| !g.lock().unwrap().is_empty()) {
            self.ticking_changed();
            self.dirty.store(false, Ordering::Relaxed);
        }
        let sb = self.scoreboard.lock().unwrap();
        eprintln!("ワールドの状態: {} を読んだ（objective {} 個・ticking area {} 個）", path.display(), sb.objectives.len(), self.ticking_areas.lock().unwrap().len());
        EID_LOADED.store(j["next_eid"].as_u64().unwrap_or(0), Ordering::Relaxed);
        j["time"].as_i64()
    }

    /// 変わっていれば書く（一時ファイル→名前の付け替え）。
    /// 書く（時刻は毎回変わるので、呼ばれたら書く）。
    pub fn save(&self, body: &super::survival::BodyShared, time: i64) {
        self.dirty.store(false, Ordering::Relaxed);
        let Some(path) = self.path.lock().unwrap().clone() else { return };
        let rules: serde_json::Map<String, serde_json::Value> = body
            .gamerules
            .all()
            .into_iter()
            .map(|(k, v)| {
                let v = match v {
                    RuleValue::Bool(b) => serde_json::json!(b),
                    RuleValue::Int(i) => serde_json::json!(i),
                };
                (k, v)
            })
            .collect();
        let w = self.weather.lock().unwrap().clone();
        let sb = self.scoreboard.lock().unwrap().clone();
        let objs: Vec<serde_json::Value> = sb
            .objectives
            .iter()
            .map(|o| serde_json::json!({"name": o.name, "display": o.display, "criteria": o.criteria, "scores": o.scores}))
            .collect();
        let display: serde_json::Map<String, serde_json::Value> = sb.display.iter().map(|(k, (o, s))| (k.clone(), serde_json::json!([o, s]))).collect();
        let end_fight = {
            let f = self.end_fight.lock().unwrap().clone();
            serde_json::json!({"killed": f.killed, "active": f.active, "gateways": f.gateways, "crystals": f.crystals, "dragon_hp": f.dragon_hp})
        };
        let j = serde_json::json!({
            "gamerules": rules,
            "weather": {"rain": w.rain, "thunder": w.thunder, "timer": w.timer},
            "spawn": *self.world_spawn.lock().unwrap(),
            "difficulty": body.difficulty(),
            "time": time,
            "mob_events": *self.mob_events.lock().unwrap(),
            "ticking_areas": self.ticking_areas.lock().unwrap().iter().map(|a| serde_json::json!({
                "name": a.name, "dim": a.dim, "from": [a.from.0, a.from.1], "to": [a.to.0, a.to.1], "radius": a.circle, "preload": a.preload
            })).collect::<Vec<_>>(),
            "scoreboard": {"objectives": objs, "display": display},
            "entity_ticking": crate::game::dim::all().into_iter().filter_map(|d| {
                let g = self.ent_ticking[crate::game::dim::idx(d)].lock().unwrap();
                if g.is_empty() {
                    return None;
                }
                let mut v: Vec<[i32; 3]> = g.iter().map(|(c, r)| [c.0, c.1, *r]).collect();
                v.sort_unstable();
                Some((d.to_string(), serde_json::json!(v)))
            }).collect::<serde_json::Map<_, _>>(),
            "end_fight": end_fight,
            "raids": self.raids.lock().unwrap().clone(),
            "next_eid": EID_HIGH.load(Ordering::Relaxed),
        });
        let text = serde_json::to_string_pretty(&j).unwrap_or_default();
        if let Err(e) = crate::config::write_atomic(&path, text.as_bytes()) {
            eprintln!("{} を書けない: {e}", path.display());
            self.mark_dirty();
        }
    }
}

/// 生き返る・初めて入る場所（目の高さ）。/spawnpoint → /setworldspawn → level.dat の出現地点（spawn）の順。
pub fn spawn_point(spawn: [f32; 3], ws: &WorldState, extra: Option<&PlayerExtra>) -> [f32; 3] {
    // 使えない値（BDS の「無し」= i32::MIN など）は飛ばす（12/13 Earth: 奈落で死んで (-2147483648, …) へ生き返り、その位置で保存されてクライアントが読み込み中に落ちた）
    let p = extra.and_then(|e| e.spawn_point).filter(|p| sane_block(*p)).or(ws.world_spawn.lock().unwrap().filter(|p| sane_block(*p)));
    match p {
        Some(p) => [p[0] as f32 + 0.5, p[1] as f32 + 1.62, p[2] as f32 + 0.5],
        None => spawn,
    }
}

/// ブロックの位置として使えるか。BDS はプレイヤーの記録で「出現地点が無い」を SpawnX/Y/Z = i32::MIN、
/// 「ベッドが無い」を SpawnBlockPositionX/Y/Z = i32::MIN（SpawnDimension 3）で持つ。それを本物の位置として読まない。
pub fn sane_block(p: [i32; 3]) -> bool {
    // unsigned_abs: i32::MIN.abs() は桁あふれ（デバッグでは panic、リリースでは i32::MIN のまま＝範囲内に見える）
    p[0].unsigned_abs() <= 30_000_000 && p[2].unsigned_abs() <= 30_000_000 && (-20_000..=20_000).contains(&p[1])
}

/// プレイヤー・物の位置として使えるか（有限で、ワールドの端 3000 万の中・高さも常識の中）
pub fn sane_pos(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite()) && p[0].abs() <= 30_000_000.0 && p[2].abs() <= 30_000_000.0 && (-20_000.0..=20_000.0).contains(&p[1])
}

// ---- プレイヤーごと ----

/// プレイヤーの付け足し（タグ・出現地点・霧）。経験値は survival.rs の Body。
#[derive(Clone, Debug, Default)]
pub struct PlayerExtra {
    pub tags: Vec<String>,
    /// /spawnpoint で決めた出現地点
    pub spawn_point: Option<[i32; 3]>,
    /// その次元（/spawnpoint を打った次元・Player.setSpawnPoint の dimension。0 = オーバーワールド）
    pub spawn_dim: i32,
    /// ベッド・リスポーンアンカーで決めた出現地点（ブロックの位置, 次元）。/spawnpoint より新しく決めたほうが効く（sleep.rs）
    pub bed: Option<([i32; 3], i32)>,
    /// /fog の積み重ね（userProvidedId, fogId）
    pub fog: Vec<(String, String)>,
}

impl PlayerExtra {
    /// プレイヤーのデータ（BDS と同じ名前: Tags・SpawnX/Y/Z）へ書く。
    pub fn to_nbt(&self, c: &mut Compound) {
        c.insert("Tags", Value::List(8, self.tags.iter().map(|t| Value::String(t.clone())).collect()));
        if let Some(p) = self.spawn_point {
            c.insert("SpawnX", Value::Int(p[0]));
            c.insert("SpawnY", Value::Int(p[1]));
            c.insert("SpawnZ", Value::Int(p[2]));
            if self.spawn_dim != 0 {
                c.insert("KaroSpawnDimension", Value::Int(self.spawn_dim));
            }
        }
        // BDS と同じ名前（SpawnBlockPositionX/Y/Z・SpawnDimension）
        if let Some((p, d)) = self.bed {
            c.insert("SpawnBlockPositionX", Value::Int(p[0]));
            c.insert("SpawnBlockPositionY", Value::Int(p[1]));
            c.insert("SpawnBlockPositionZ", Value::Int(p[2]));
            c.insert("SpawnDimension", Value::Int(d));
        }
    }
    pub fn from_nbt(&mut self, c: &Compound) {
        if let Some(Value::List(_, l)) = c.get("Tags") {
            self.tags = l.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect();
        }
        if let (Some(x), Some(y), Some(z)) = (c.int("SpawnX"), c.int("SpawnY"), c.int("SpawnZ")) {
            let p = [x as i32, y as i32, z as i32];
            // BDS の「無し」（i32::MIN）は読まない（読むと死んだときにそこへ生き返る）
            if sane_block(p) {
                self.spawn_point = Some(p);
                self.spawn_dim = c.int("KaroSpawnDimension").unwrap_or(0) as i32;
            }
        }
        if let (Some(x), Some(y), Some(z)) = (c.int("SpawnBlockPositionX"), c.int("SpawnBlockPositionY"), c.int("SpawnBlockPositionZ")) {
            let p = [x as i32, y as i32, z as i32];
            if sane_block(p) {
                self.bed = Some((p, c.int("SpawnDimension").unwrap_or(0) as i32));
            }
        }
    }
}

/// 保存のスレッド（main）を今すぐ起こす合図。待たない
pub static SAVE_NUDGE: (Mutex<bool>, std::sync::Condvar) = (Mutex::new(false), std::sync::Condvar::new());

pub fn save_nudge() {
    *SAVE_NUDGE.0.lock().unwrap() = true;
    SAVE_NUDGE.1.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS のプレイヤー記録の「出現地点・ベッドが無い」（i32::MIN）は読まない（12/13 Earth の (-2147483648, …)）
    #[test]
    fn bds_unset_spawn_is_none() {
        let mut c = Compound::new();
        for k in ["SpawnX", "SpawnY", "SpawnZ", "SpawnBlockPositionX", "SpawnBlockPositionY", "SpawnBlockPositionZ"] {
            c.insert(k, Value::Int(i32::MIN));
        }
        c.insert("SpawnDimension", Value::Int(3));
        let mut e = PlayerExtra::default();
        e.from_nbt(&c);
        assert_eq!(e.spawn_point, None);
        assert_eq!(e.bed, None);
        // 本物の値は読む
        let mut c = Compound::new();
        for (k, v) in [("SpawnX", 10), ("SpawnY", 64), ("SpawnZ", -20)] {
            c.insert(k, Value::Int(v));
        }
        let mut e = PlayerExtra::default();
        e.from_nbt(&c);
        assert_eq!(e.spawn_point, Some([10, 64, -20]));
    }

    #[test]
    fn spawn_point_skips_bad_values() {
        let ws = WorldState::new(10);
        let fallback = [1.5, 70.0, 2.5];
        let e = PlayerExtra { spawn_point: Some([i32::MIN; 3]), ..Default::default() };
        assert_eq!(spawn_point(fallback, &ws, Some(&e)), fallback);
        *ws.world_spawn.lock().unwrap() = Some([i32::MIN; 3]);
        assert_eq!(spawn_point(fallback, &ws, Some(&e)), fallback);
        *ws.world_spawn.lock().unwrap() = Some([100, 65, 200]);
        assert_eq!(spawn_point(fallback, &ws, Some(&e)), [100.5, 66.62, 200.5]);
        let e = PlayerExtra { spawn_point: Some([5, 80, 6]), ..Default::default() };
        assert_eq!(spawn_point(fallback, &ws, Some(&e)), [5.5, 81.62, 6.5]);
    }

    #[test]
    fn sane_positions() {
        assert!(sane_pos([0.0, 64.0, 0.0]));
        assert!(sane_pos([-29_999_999.0, -64.0, 15011.8]));
        assert!(!sane_pos([-2147483648.0; 3]));
        assert!(!sane_pos([f32::NAN, 64.0, 0.0]));
        assert!(!sane_pos([0.0, f32::NEG_INFINITY, 0.0]));
        // x だけ・z だけ i32::MIN でも範囲外（abs の桁あふれで通らないこと）
        assert!(!sane_block([i32::MIN, 64, 0]));
        assert!(!sane_block([0, 64, i32::MIN]));
        assert!(sane_block([-30_000_000, -64, 30_000_000]));
    }
}
