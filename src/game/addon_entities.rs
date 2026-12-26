//! 行動パックの entities/*.json（独自モブ）を読む。コンポーネントを 1 つずつ動かす仕組み（インタプリタ）は作らず、
//! よく使う値だけを型にして、モブの AI の型（mobs/defs.rs の Brain）へ当てはめる。
//!
//! 読むもの（ほかは読み捨てる）:
//! - description: identifier・is_spawnable・is_summonable・spawn_category・properties（int/float/bool/enum）
//! - components と component_groups: health・movement・collision_box・scale・type_family・physics・pushable・
//!   knockback_resistance・fire_immune・attack・follow_range・loot・equipment・variant・mark_variant・skin_id・
//!   damage_sensor・timer・instant_despawn・burns_in_daylight・experience_reward・custom_hit_test・can_fly・can_climb・
//!   behavior.random_stroll・look_at_player・nearest_attackable_target・melee_attack/melee_box_attack・hurt_by_target・
//!   float・panic・ranged_attack + shooter・explode
//! - events: add/remove（component_groups）・set_property（定数と「q.property('x') < N ? q.property('x') + 1 : 0」の数え上げ）・
//!   sequence・randomize・trigger・filters（bool_property・int_property・enum_property と all_of/any_of/none_of）
//!
//! AI の型への当てはめ（mobs/custom.rs の brain_of）:
//! | 持っているもの | 型 |
//! |---|---|
//! | explode と、プレイヤーを狙う | Exploder（クリーパー） |
//! | ranged_attack と、プレイヤーを狙う | Ranged（スケルトン） |
//! | nearest_attackable_target（プレイヤー）と melee_attack / melee_box_attack / attack | Melee（ゾンビ） |
//! | hurt_by_target と attack（自分からは狙わない） | Melee の仕返しだけ（retaliate） |
//! | panic か random_stroll | Animal（歩き回る・殴られたら逃げる） |
//! | どれも無い | Still（動かない。look_at_player があれば見るだけ） |
//!
//! パケット（BDS 1.26.66 に Earth の 5 パックを入れて撮って確かめた。PLAN.md「独自モブ」）:
//! - AvailableActorIdentifiers: バニラの一覧に {bid "minecraft:", hasspawnegg = is_spawnable, id, rid, summonable = is_summonable} を足す。
//!   rid は 257 から（番号の無いバニラ＝minecraft:player もパックで上書きされると付け直される）。BDS の並びはハッシュの順で再現できない。
//! - SyncActorProperty: client_sync の property を持つ種類ごとに 1 つ。{properties: [名前の順に {max,min,name,type} など], type}。
//!   type: 0 int・1 float・2 bool・3 enum（"enum" に値の一覧）。AddActor の番号はこの並びの位置。

use super::addon::{walk_json, Pack, J};
use crate::proto::nbt::{Compound, Enc, Value};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum PKind {
    Int { min: i32, max: i32, def: i32 },
    Float { min: f32, max: f32, def: f32 },
    Bool(bool),
    Enum(Vec<String>, i32),
}

#[derive(Clone, Debug)]
pub struct PropDef {
    pub name: String,
    pub kind: PKind,
    /// client_sync（クライアントへ送る）
    pub sync: bool,
    /// 送るときの番号（sync のものだけ、名前の順）
    pub net_index: u32,
}

/// property の値（int・bool・enum は I、float は F）
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PVal {
    I(i32),
    F(f32),
}

/// 当たりの箱（custom_hit_test）: 幅・高さ・中心
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitBox {
    pub w: f32,
    pub h: f32,
    pub pivot: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    /// None = 全部（all）
    pub cause: Option<String>,
    pub deals: bool,
    pub multiplier: f32,
    /// on_damage の出来事（あれば、ダメージはスクリプトが扱う前提のもの → スクリプトを動かさないのでダメージは通す）
    pub event: Option<String>,
    /// on_damage の filters の has_damage（== なら true）。これに合うダメージだけに効く
    pub only: Option<(bool, String)>,
    /// on_damage に出来事か filters がある（体力をスクリプトが扱う前提のもの）
    pub script: bool,
    /// on_damage の filters（木。other・damager は殴った相手）
    pub filters: crate::game::bp::filter::F,
    /// on_damage の出来事を誰に起こすか
    pub target: crate::game::bp::filter::Subj,
    /// deals_damage が no_but_side_effects_apply（傷は無いが燃える・飛ばされる）
    pub side_effects: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    /// tick（範囲なら最小と最大）
    pub ticks: (u32, u32),
    pub looping: bool,
    pub event: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub range: f32,
    pub must_see: bool,
    pub players: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Melee {
    pub speed: f32,
    pub cooldown: u32,
    pub on_attack: Option<String>,
}

/// コンポーネントの値（None = このかたまりには無い）。base の上に、足した component_groups を順に重ねる。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comps {
    pub health: Option<(f32, f32)>,
    pub movement: Option<f32>,
    pub collision: Option<(f32, f32)>,
    pub scale: Option<f32>,
    pub families: Option<Vec<String>>,
    /// physics: (重力, 当たり判定)
    pub physics: Option<(bool, bool)>,
    pub pushable: Option<bool>,
    /// pushable の is_pushable_by_piston（ピストンはまだエンティティを動かさない。値だけ持つ）
    pub piston_pushable: Option<bool>,
    /// pushable_by_entity（1.26.30 からの書き方。あれば人・モブに押される）
    pub pushable_by_entity: Option<bool>,
    pub kb_resist: Option<f32>,
    pub fire_immune: Option<bool>,
    pub attack: Option<f32>,
    pub follow_range: Option<f32>,
    pub loot: Option<String>,
    pub equipment: Option<String>,
    pub variant: Option<i32>,
    pub mark_variant: Option<i32>,
    pub skin_id: Option<i32>,
    pub sensors: Option<Vec<Sensor>>,
    pub timer: Option<Timer>,
    pub instant_despawn: Option<bool>,
    pub burns: Option<bool>,
    pub xp: Option<(i32, i32)>,
    pub hitboxes: Option<Vec<HitBox>>,
    pub can_fly: Option<bool>,
    pub can_climb: Option<bool>,
    pub stroll: Option<f32>,
    pub look: Option<bool>,
    pub target: Option<Target>,
    pub melee: Option<Melee>,
    pub hurt_by: Option<bool>,
    pub float: Option<bool>,
    pub panic: Option<f32>,
    /// (間隔の秒 min・max, 届く距離)
    pub ranged: Option<(f32, f32, f32)>,
    pub shooter: Option<String>,
    /// (強さ, 導火線の秒, ブロックを壊すか)
    pub explode: Option<(f32, f32, bool)>,
    /// tick_world の半径（チャンク。2〜6）。人がいなくてもまわりを動かす（ダンジョンのゲート・国のコア）
    pub tick_world: Option<i32>,
    pub inventory: Option<(usize, String, bool, bool, bool, i32)>,
    /// 決まった欄に入らない部品（振る舞い・センサー・on_*・乗る/なつく/子供など。bp/entity.rs）
    pub x: crate::game::bp::entity::X,
}

impl Comps {
    /// other にあるものを上書きする
    pub fn overlay(&mut self, o: &Comps) {
        macro_rules! ov {
            ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f.clone(); } )* };
        }
        ov!(
            health, movement, collision, scale, families, physics, pushable, piston_pushable, pushable_by_entity, kb_resist, fire_immune, attack, follow_range, loot, equipment, variant, mark_variant, skin_id,
            sensors, timer, instant_despawn, burns, xp, hitboxes, can_fly, can_climb, stroll, look, target, melee, hurt_by, float, panic, ranged, shooter, explode, tick_world, inventory
        );
        self.x.overlay(&o.x);
    }
}

pub use crate::game::bp::filter::F as Filter;
use crate::game::bp::filter::Subj;
use crate::game::bp::molang::Expr;

#[derive(Clone, Debug)]
pub enum SetVal {
    Const(PVal),
    /// q.property('x') < max ? q.property('x') + 1 : 0（よく使う形なので木にせず数える）
    Inc(i32),
    /// そのほかの Molang（木にしたもの）
    Expr(Expr),
}

#[derive(Clone, Debug, Default)]
pub struct Ev {
    pub filter: Option<Filter>,
    pub remove: Vec<u16>,
    pub add: Vec<u16>,
    pub set: Vec<(u16, SetVal)>,
    pub sequence: Vec<Ev>,
    pub randomize: Vec<(f32, Ev)>,
    /// first_valid（filters が通った最初の 1 つだけ）
    pub first_valid: Vec<Ev>,
    /// trigger（出来事の名前・誰に）
    pub trigger: Option<(String, Subj)>,
    /// queue_command（誰が・コマンドの行。次の tick にまとめて実行）
    pub commands: Vec<(Subj, Vec<String>)>,
    /// emit_vibration（ゲームの出来事の名前）
    pub vibration: Option<String>,
    /// reset_target（狙いを外す）
    pub reset_target: bool,
    /// play_sound（サウンドの名前）
    pub sound: Option<String>,
    /// emit_particle（粒の名前）
    pub particle: Option<String>,
    /// set_home_position（今の位置を家に）
    pub set_home: bool,
    /// stop_movement（横を止める, 縦を止める）
    pub stop_movement: Option<(bool, bool)>,
    /// drop_item（0〜3 防具 頭・胴・脚・足 / 4 手 / 5 体）
    pub drop_slot: Option<u8>,
    /// execute_event_on_home_block（家のブロックへ送る出来事）
    pub home_event: Option<String>,
}

pub struct EntityDef {
    pub id: String,
    pub spawnable: bool,
    pub summonable: bool,
    pub category: String,
    /// 名前の順
    pub props: Vec<PropDef>,
    pub base: Comps,
    pub groups: Vec<(String, Comps)>,
    pub events: HashMap<String, Ev>,
    /// description の animations・scripts（行動パックのアニメーションとアニメーションコントローラー。bp/anim.rs）
    pub anims: super::bp::anim::Refs,
    /// 押し合いの範囲に余白がある（format_version が 1.26.40 より前。mobs/push.rs）
    pub push_slack: bool,
}

impl EntityDef {
    pub fn group_index(&self, name: &str) -> Option<u16> {
        self.groups.iter().position(|g| g.0 == name).map(|i| i as u16)
    }
    pub fn prop_index(&self, name: &str) -> Option<u16> {
        self.props.iter().position(|p| p.name == name).map(|i| i as u16)
    }
    pub fn default_props(&self) -> Vec<PVal> {
        self.props
            .iter()
            .map(|p| match &p.kind {
                PKind::Int { def, .. } => PVal::I(*def),
                PKind::Float { def, .. } => PVal::F(*def),
                PKind::Bool(b) => PVal::I(*b as i32),
                PKind::Enum(_, d) => PVal::I(*d),
            })
            .collect()
    }
    /// tick_world の半径（base に足したかたまりを重ねた結果。Comps を作らずに引く）
    pub fn tick_world(&self, groups: &[u16]) -> Option<i32> {
        let mut r = self.base.tick_world;
        for &g in groups {
            if let Some((_, gc)) = self.groups.get(g as usize) {
                r = gc.tick_world.or(r);
            }
        }
        r
    }
    /// どこかに tick_world があるか（無い種類は毎回見ない）
    pub fn has_tick_world(&self) -> bool {
        self.base.tick_world.is_some() || self.groups.iter().any(|g| g.1.tick_world.is_some())
    }
    /// base に、足した順の component_groups を重ねたもの
    pub fn comps(&self, groups: &[u16]) -> Comps {
        let mut c = self.base.clone();
        for &g in groups {
            if let Some((_, gc)) = self.groups.get(g as usize) {
                c.overlay(gc);
            }
        }
        c
    }
    pub fn synced(&self) -> bool {
        self.props.iter().any(|p| p.sync)
    }
}

fn fl(v: &J) -> Option<f32> {
    v.as_f64().map(|x| x as f32)
}

/// 数か {min,max} か [min,max] → (min, max)
fn range(v: &J) -> Option<(f32, f32)> {
    match v {
        J::Number(n) => n.as_f64().map(|x| (x as f32, x as f32)),
        J::Object(_) => Some((fl(&v["range_min"]).or(fl(&v["min"]))?, fl(&v["range_max"]).or(fl(&v["max"]))?)),
        J::Array(a) if a.len() == 2 => Some((fl(&a[0])?, fl(&a[1])?)),
        _ => None,
    }
}

fn event_name(v: &J) -> Option<String> {
    match v {
        J::String(s) => Some(s.clone()),
        J::Object(_) => v["event"].as_str().map(String::from),
        _ => None,
    }
}

/// フィルターの中に「相手が player の家族」があるか
fn mentions_player(v: &J) -> bool {
    match v {
        J::Object(o) => {
            (o.get("test").and_then(|x| x.as_str()) == Some("is_family") && o.get("value").and_then(|x| x.as_str()) == Some("player") && o.get("subject").and_then(|x| x.as_str()).unwrap_or("other") == "other")
                || o.values().any(mentions_player)
        }
        J::Array(a) => a.iter().any(mentions_player),
        _ => false,
    }
}

/// フィルターの中の最初の has_damage（== なら true）
fn has_damage(v: &J) -> Option<(bool, String)> {
    match v {
        J::Object(o) => {
            if o.get("test").and_then(|x| x.as_str()) == Some("has_damage") {
                let eq = !matches!(o.get("operator").and_then(|x| x.as_str()), Some("!=" | "<>" | "not"));
                return o.get("value").and_then(|x| x.as_str()).map(|s| (eq, s.to_string()));
            }
            o.values().find_map(has_damage)
        }
        J::Array(a) => a.iter().find_map(has_damage),
        _ => None,
    }
}

/// experience_reward の on_death（数か Molang）→ (min, max)。プレイヤーが倒した・大人として、乱数を 0 と 1 で 2 回計算する。
fn xp_of(v: &J) -> Option<(i32, i32)> {
    use crate::game::bp::molang::{Env, Q, V};
    struct XpEnv(f32);
    impl Env for XpEnv {
        fn query(&mut self, q: Q, _a: &[V]) -> V {
            match q {
                Q::LastHitByPlayer | Q::IsAlive => V::N(1.0),
                _ => V::N(0.0),
            }
        }
        fn random(&mut self) -> f32 {
            self.0
        }
    }
    let e = crate::game::bp::molang::from_json(v)?;
    let a = e.num(&mut XpEnv(0.0));
    let b = e.num(&mut XpEnv(0.999));
    Some((a.min(b).round() as i32, a.max(b).round() as i32))
}

pub fn parse_comps(c: &J, props: crate::game::bp::filter::PropLookup) -> Comps {
    let mut o = Comps::default();
    let Some(m) = c.as_object() else { return o };
    for (full, v) in m {
        let took = o.x.parse(full, v, props);
        let k = full.strip_prefix("minecraft:").unwrap_or(full);
        let known = true;
        match k {
            "health" => {
                let val = range(&v["value"]).map(|r| r.1).or(fl(&v["max"])).unwrap_or(10.0);
                o.health = Some((val, fl(&v["max"]).unwrap_or(val)));
            }
            "movement" => o.movement = range(&v["value"]).map(|r| r.0).or(fl(&v["max"])),
            "collision_box" => o.collision = Some((fl(&v["width"]).unwrap_or(1.0), fl(&v["height"]).unwrap_or(1.0))),
            "scale" => o.scale = fl(&v["value"]),
            // 既定は BDS の文書どおり（大きさ 5・container_type none）
            "inventory" => {
                o.inventory = Some((
                    v["inventory_size"].as_u64().unwrap_or(5).min(256) as usize,
                    v["container_type"].as_str().unwrap_or("none").to_string(),
                    v["can_be_siphoned_from"].as_bool().unwrap_or(false),
                    v["private"].as_bool().unwrap_or(false),
                    v["restrict_to_owner"].as_bool().unwrap_or(false),
                    v["additional_slots_per_strength"].as_i64().unwrap_or(0) as i32,
                ))
            }
            "type_family" => o.families = Some(v["family"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()),
            "physics" => o.physics = Some((v["has_gravity"].as_bool().unwrap_or(true), v["has_collision"].as_bool().unwrap_or(true))),
            "pushable" => {
                o.pushable = Some(v["is_pushable"].as_bool().unwrap_or(true));
                o.piston_pushable = Some(v["is_pushable_by_piston"].as_bool().unwrap_or(true));
            }
            "pushable_by_entity" => o.pushable_by_entity = Some(true),
            // 数だけの形（"knockback_resistance": 10000）も BDS は受け付ける。1 を超える値は 1（まったく飛ばない）
            "knockback_resistance" => o.kb_resist = fl(&v["value"]).or_else(|| fl(&v)).map(|r| r.clamp(0.0, 1.0)),
            "fire_immune" => o.fire_immune = Some(v.as_bool().unwrap_or(true)),
            // 半径の既定は 2・2〜6（BDS の文書）
            "tick_world" => o.tick_world = Some(v["radius"].as_i64().unwrap_or(2).clamp(2, 6) as i32),
            "attack" => o.attack = range(&v["damage"]).map(|r| (r.0 + r.1) / 2.0),
            // 古い形の傷（BDS のバニラでは attack と同じ値の control 用。attack が無いときだけ使う）
            "attack_damage" => {
                if o.attack.is_none() {
                    o.attack = range(&v["value"]).map(|r| (r.0 + r.1) / 2.0)
                }
            }
            "follow_range" => o.follow_range = fl(&v["value"]),
            "loot" => o.loot = v["table"].as_str().map(String::from),
            "equipment" => o.equipment = v["table"].as_str().map(String::from),
            "variant" => o.variant = v["value"].as_i64().map(|x| x as i32),
            "mark_variant" => o.mark_variant = v["value"].as_i64().map(|x| x as i32),
            "skin_id" => o.skin_id = v["value"].as_i64().map(|x| x as i32),
            "damage_sensor" => {
                let t = match &v["triggers"] {
                    J::Array(a) => a.clone(),
                    J::Object(_) => vec![v["triggers"].clone()],
                    _ => vec![v.clone()],
                };
                o.sensors = Some(
                    t.iter()
                        .map(|x| Sensor {
                            cause: x["cause"].as_str().filter(|c| *c != "all").map(String::from),
                            deals: match &x["deals_damage"] {
                                J::Bool(b) => *b,
                                J::String(s) => s != "no",
                                _ => true,
                            },
                            multiplier: fl(&x["damage_multiplier"]).unwrap_or(1.0),
                            event: x.get("on_damage").and_then(|d| d["event"].as_str()).map(String::from),
                            only: x.get("on_damage").and_then(|d| has_damage(&d["filters"])),
                            script: x.get("on_damage").is_some_and(|d| d.get("event").is_some() || d.get("filters").is_some()),
                            filters: x.get("on_damage").and_then(|d| d.get("filters")).map(|f| crate::game::bp::filter::parse(f, props)).unwrap_or_default(),
                            target: crate::game::bp::filter::subj_of(x.get("on_damage").and_then(|d| d["target"].as_str()).unwrap_or("self")),
                            side_effects: x["deals_damage"].as_str() == Some("no_but_side_effects_apply"),
                        })
                        .collect(),
                );
            }
            "timer" => {
                let (a, b) = range(&v["time"]).unwrap_or((0.0, 0.0));
                let rt = v["random_time_choices"].as_array().map(|x| x.iter().filter_map(|w| fl(&w["value"])).fold((f32::MAX, 0f32), |m, t| (m.0.min(t), m.1.max(t))));
                let (a, b) = rt.filter(|r| r.0 <= r.1).unwrap_or((a, b));
                o.timer = Some(Timer { ticks: ((a * 20.0) as u32, (b * 20.0) as u32), looping: v["looping"].as_bool().unwrap_or(true), event: v.get("time_down_event").and_then(event_name) });
            }
            "instant_despawn" => o.instant_despawn = Some(true),
            "burns_in_daylight" => o.burns = Some(true),
            "experience_reward" => o.xp = xp_of(&v["on_death"]),
            "custom_hit_test" => {
                o.hitboxes = Some(
                    v["hitboxes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|h| {
                            let p = h["pivot"].as_array().map(|a| [0, 1, 2].map(|i| a.get(i).and_then(fl).unwrap_or(0.0))).unwrap_or([0.0; 3]);
                            HitBox { w: fl(&h["width"]).unwrap_or(1.0), h: fl(&h["height"]).unwrap_or(1.0), pivot: p }
                        })
                        .collect(),
                )
            }
            "can_fly" => o.can_fly = Some(true),
            "can_climb" => o.can_climb = Some(true),
            "behavior.random_stroll" | "behavior.random_hover" | "behavior.random_fly" | "behavior.float_wander" => o.stroll = Some(fl(&v["speed_multiplier"]).unwrap_or(1.0)),
            "behavior.look_at_player" | "behavior.random_look_around" => o.look = Some(true),
            "behavior.nearest_attackable_target" | "behavior.nearest_prioritized_attackable_target" => {
                let players = mentions_player(&v["entity_types"]);
                let range = v["entity_types"].as_array().into_iter().flatten().filter_map(|e| fl(&e["max_dist"])).fold(0f32, f32::max);
                o.target = Some(Target { range: if range > 0.0 { range } else { fl(&v["within_radius"]).unwrap_or(0.0) }, must_see: v["must_see"].as_bool().unwrap_or(false), players });
            }
            "behavior.melee_attack" | "behavior.melee_box_attack" | "behavior.swoop_attack" => {
                o.melee = Some(Melee {
                    speed: fl(&v["speed_multiplier"]).unwrap_or(1.0),
                    cooldown: (fl(&v["cooldown_time"]).unwrap_or(1.0) * 20.0).max(1.0) as u32,
                    on_attack: v.get("on_attack").and_then(event_name),
                })
            }
            "behavior.hurt_by_target" => o.hurt_by = Some(true),
            "behavior.float" => o.float = Some(true),
            "behavior.panic" => o.panic = Some(fl(&v["speed_multiplier"]).unwrap_or(1.25)),
            "behavior.ranged_attack" => {
                let lo = fl(&v["attack_interval_min"]).or(fl(&v["attack_interval"])).unwrap_or(1.0);
                let hi = fl(&v["attack_interval_max"]).unwrap_or(lo);
                o.ranged = Some((lo, hi, fl(&v["attack_radius"]).unwrap_or(15.0)));
            }
            "shooter" => o.shooter = v["def"].as_str().map(String::from),
            "explode" => {
                let fuse = range(&v["fuse_length"]).map(|r| r.0).unwrap_or(1.5);
                o.explode = Some((fl(&v["power"]).unwrap_or(3.0), fuse, v["breaks_blocks"].as_bool().unwrap_or(true)));
            }
            _ => {
                if !took {
                    crate::game::bp::entity::note_unknown(full);
                }
            }
        }
        let _ = known;
    }
    o
}

fn parse_props(d: &J) -> Vec<PropDef> {
    let mut v: Vec<PropDef> = vec![];
    for (name, p) in d["properties"].as_object().into_iter().flatten() {
        let kind = match p["type"].as_str().unwrap_or("") {
            "int" => {
                let (lo, hi) = p["range"].as_array().map(|a| (a.first().and_then(|x| x.as_i64()).unwrap_or(0) as i32, a.get(1).and_then(|x| x.as_i64()).unwrap_or(0) as i32)).unwrap_or((0, 0));
                PKind::Int { min: lo, max: hi, def: p["default"].as_i64().map(|x| x as i32).unwrap_or(lo).clamp(lo, hi.max(lo)) }
            }
            "float" => {
                let (lo, hi) = p["range"].as_array().map(|a| (a.first().and_then(fl).unwrap_or(0.0), a.get(1).and_then(fl).unwrap_or(0.0))).unwrap_or((0.0, 0.0));
                PKind::Float { min: lo, max: hi, def: fl(&p["default"]).unwrap_or(lo).clamp(lo, hi.max(lo)) }
            }
            "bool" => PKind::Bool(p["default"].as_bool().unwrap_or(false)),
            "enum" => {
                let vals: Vec<String> = p["values"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                let d = p["default"].as_str().and_then(|s| vals.iter().position(|x| x == s)).unwrap_or(0) as i32;
                PKind::Enum(vals, d)
            }
            _ => continue,
        };
        v.push(PropDef { name: name.clone(), kind, sync: p["client_sync"].as_bool().unwrap_or(false), net_index: 0 });
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    let mut n = 0;
    for p in v.iter_mut().filter(|p| p.sync) {
        p.net_index = n;
        n += 1;
    }
    v
}

/// property の名前 → (番号, enum の値)
fn prop_lookup(props: &[PropDef]) -> impl Fn(&str) -> Option<(u16, Option<Vec<String>>)> + '_ {
    move |n: &str| {
        props.iter().position(|p| p.name == n).map(|i| {
            (
                i as u16,
                match &props[i].kind {
                    PKind::Enum(v, _) => Some(v.clone()),
                    _ => None,
                },
            )
        })
    }
}

fn parse_filter(v: &J, props: &[PropDef]) -> Filter {
    crate::game::bp::filter::parse(v, &prop_lookup(props))
}

/// 「q.property('a') < 65535 ? q.property('a') + 1 : 0」（空白・q./query. の違いは許す）
fn parse_inc(s: &str, name: &str) -> Option<i32> {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().replace("query.", "q.").replace('"', "'");
    let p = format!("q.property('{name}')");
    let rest = t.strip_prefix(&format!("{p}<"))?;
    let (n, rest) = rest.split_once('?')?;
    let max: i32 = n.parse().ok()?;
    (rest == format!("{p}+1:0")).then_some(max)
}

fn parse_event(v: &J, props: &[PropDef], groups: &[(String, Comps)]) -> Ev {
    let gi = |n: &J| -> Vec<u16> {
        n["component_groups"].as_array().into_iter().flatten().filter_map(|g| g.as_str()).filter_map(|g| groups.iter().position(|x| x.0 == g).map(|i| i as u16)).collect()
    };
    let mut e = Ev { filter: v.get("filters").map(|f| parse_filter(f, props)), remove: gi(&v["remove"]), add: gi(&v["add"]), ..Default::default() };
    for (name, val) in v["set_property"].as_object().into_iter().flatten() {
        let Some(i) = props.iter().position(|p| &p.name == name) else { continue };
        let sv = match (val, &props[i].kind) {
            (J::Bool(b), _) => SetVal::Const(PVal::I(*b as i32)),
            (J::Number(n), PKind::Float { .. }) => SetVal::Const(PVal::F(n.as_f64().unwrap_or(0.0) as f32)),
            (J::Number(n), _) => SetVal::Const(PVal::I(n.as_f64().unwrap_or(0.0) as i32)),
            (J::String(s), PKind::Enum(vals, _)) if vals.contains(s) => SetVal::Const(PVal::I(vals.iter().position(|x| x == s).unwrap() as i32)),
            (J::String(s), _) => match parse_inc(s, name) {
                Some(m) => SetVal::Inc(m),
                None => match s.trim() {
                    "true" => SetVal::Const(PVal::I(1)),
                    "false" => SetVal::Const(PVal::I(0)),
                    x => match x.parse::<f32>() {
                        Ok(f) if matches!(props[i].kind, PKind::Float { .. }) => SetVal::Const(PVal::F(f)),
                        Ok(f) => SetVal::Const(PVal::I(f as i32)),
                        // そのほかの Molang は木にする（読めなければ飛ばす）
                        Err(_) => match crate::game::bp::molang::parse(x) {
                            Ok(e) => SetVal::Expr(e),
                            Err(err) => {
                                eprintln!("アドオン: set_property の式が読めない「{x}」: {err}");
                                continue;
                            }
                        },
                    },
                },
            },
            _ => continue,
        };
        e.set.push((i as u16, sv));
    }
    e.sequence = v["sequence"].as_array().into_iter().flatten().map(|x| parse_event(x, props, groups)).collect();
    e.randomize = v["randomize"].as_array().into_iter().flatten().map(|x| (fl(&x["weight"]).unwrap_or(1.0), parse_event(x, props, groups))).collect();
    e.first_valid = v["first_valid"].as_array().into_iter().flatten().map(|x| parse_event(x, props, groups)).collect();
    e.trigger = v.get("trigger").and_then(|t| Some((event_name(t)?, crate::game::bp::filter::subj_of(t["target"].as_str().unwrap_or("self")))));
    // trigger の filters（{"event","filters"}）は、その出来事を起こす前に見る
    if let Some(f) = v.get("trigger").and_then(|t| t.get("filters")) {
        let f = parse_filter(f, props);
        if let Some((name, subj)) = e.trigger.take() {
            e.sequence.push(Ev { filter: Some(f), trigger: Some((name, subj)), ..Default::default() });
        }
    }
    if let Some(q) = v.get("queue_command") {
        let cmds: Vec<String> = match &q["command"] {
            J::String(c) => vec![c.clone()],
            J::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => vec![],
        };
        if !cmds.is_empty() {
            e.commands.push((crate::game::bp::filter::subj_of(q["target"].as_str().unwrap_or("self")), cmds));
        }
    }
    e.vibration = v["emit_vibration"]["vibration"].as_str().map(String::from);
    e.reset_target = v.get("reset_target").is_some();
    e.sound = v["play_sound"]["sound"].as_str().map(String::from);
    e.particle = v["emit_particle"]["particle"].as_str().map(String::from);
    e.set_home = v.get("set_home_position").is_some();
    // 推測: BDS の stop_movement は stop_horizontal_movement・stop_vertical_movement（既定はどちらも true）
    e.stop_movement = v.get("stop_movement").map(|x| (x["stop_horizontal_movement"].as_bool().unwrap_or(true), x["stop_vertical_movement"].as_bool().unwrap_or(true)));
    e.home_event = v["execute_event_on_home_block"]["event"].as_str().map(String::from);
    e.drop_slot = v.get("drop_item").map(|x| match x["slot"].as_str().unwrap_or("slot.weapon.mainhand") {
        "slot.armor.head" => 0,
        "slot.armor.chest" => 1,
        "slot.armor.legs" => 2,
        "slot.armor.feet" => 3,
        "slot.armor.body" => 5,
        _ => 4,
    });
    e
}

pub fn parse_entity(j: &J) -> Option<EntityDef> {
    let e = j.get("minecraft:entity")?;
    let d = &e["description"];
    let id = d["identifier"].as_str()?.to_string();
    let props = parse_props(d);
    let look = prop_lookup(&props);
    let groups: Vec<(String, Comps)> = e["component_groups"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), parse_comps(v, &look))).collect();
    let events = e["events"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), parse_event(v, &props, &groups))).collect();
    let base = parse_comps(&e["components"], &look);
    drop(look);
    Some(EntityDef {
        spawnable: d["is_spawnable"].as_bool().unwrap_or(false),
        summonable: d["is_summonable"].as_bool().unwrap_or(false),
        category: d["spawn_category"].as_str().unwrap_or("").to_string(),
        base,
        anims: super::bp::anim::Refs::parse(d),
        push_slack: super::addon::version_num(&j["format_version"]) < super::addon::ver(1, 26, 40),
        props,
        groups,
        events,
        id,
    })
}

/// パックの entities を読む（同じ名前は上のパックが勝つ）。(定義, AvailableActorIdentifiers の並び＝下のパックから・readdir の順)
pub fn load(packs: &[Pack]) -> (Vec<EntityDef>, Vec<String>) {
    let mut out: Vec<EntityDef> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut per_pack: Vec<Vec<String>> = vec![];
    // スクリプトの EntityXxxComponent が読む部品（スクリプトを動かすときだけ。読んだついでに作る）
    let scripts = std::env::var("KARO_SCRIPTS").as_deref() == Ok("1");
    let mut script_comps = HashMap::new();
    for p in packs {
        let mut ids = vec![];
        for (path, j) in walk_json(&p.dir, "entities") {
            let Some(def) = parse_entity(&j) else {
                if j.get("minecraft:entity").is_some() {
                    eprintln!("アドオン: モブを読めない {}", path.display());
                }
                continue;
            };
            ids.push(def.id.clone());
            if index.contains_key(&def.id) {
                continue;
            }
            if scripts {
                script_comps.insert(def.id.clone(), crate::script::host::entity_more::pack_comp_json(&j["minecraft:entity"]));
            }
            index.insert(def.id.clone(), out.len());
            out.push(def);
        }
        per_pack.push(ids);
    }
    if scripts {
        let _ = crate::script::host::entity_more::PACK_COMPS.set(script_comps);
    }
    let mut order = vec![];
    let mut seen = std::collections::HashSet::new();
    for ids in per_pack.iter().rev() {
        for id in ids {
            if seen.insert(id.clone()) {
                order.push(id.clone());
            }
        }
    }
    (out, order)
}

/// 独自モブの loot_tables（と、その中から呼ばれる表）を読む。(パス, JSON)
pub fn loot_json(packs: &[Pack], defs: &[EntityDef]) -> Vec<(String, J)> {
    let mut want: Vec<String> = vec![];
    for d in defs {
        for c in std::iter::once(&d.base).chain(d.groups.iter().map(|g| &g.1)) {
            for p in [&c.loot, &c.equipment].into_iter().flatten() {
                if !want.contains(p) {
                    want.push(p.clone());
                }
            }
        }
    }
    // パックの loot_tables の表は、どのモブからも呼ばれていなくても読む（/loot spawn ... loot "<名前>" で使える。BDS と同じ）
    for p in packs {
        let root = p.dir.join("loot_tables");
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|x| x == "json") {
                    if let Ok(rel) = path.strip_prefix(&p.dir) {
                        let rel = rel.to_string_lossy().replace('\\', "/");
                        if !want.contains(&rel) {
                            want.push(rel);
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<(String, J)> = vec![];
    // 取引の表（trade_table・economy_trade_table。trading/ で始まるパスのまま mobs/defs.rs が取引の表へ入れる）
    for d in defs {
        for c in std::iter::once(&d.base).chain(d.groups.iter().map(|g| &g.1)) {
            if let Some(t) = &c.x.trade {
                if !t.table.is_empty() && !out.iter().any(|o| o.0 == t.table) {
                    if let Some(j) = packs.iter().find_map(|p| std::fs::read(p.dir.join(&t.table)).ok().and_then(|b| super::addon::parse_json(&b))) {
                        out.push((t.table.clone(), j));
                    } else {
                        eprintln!("アドオン: 取引の表が無い {}", t.table);
                    }
                }
            }
        }
    }
    let mut i = 0;
    while i < want.len() {
        let path = want[i].clone();
        i += 1;
        let Some(j) = packs.iter().find_map(|p| std::fs::read(p.dir.join(&path)).ok().and_then(|b| super::addon::parse_json(&b))) else { continue };
        // 中から呼ばれる表
        for pool in j["pools"].as_array().into_iter().flatten() {
            for e in pool["entries"].as_array().into_iter().flatten() {
                if e["type"].as_str() == Some("loot_table") {
                    if let Some(n) = e["name"].as_str() {
                        let n = if n.ends_with(".json") { n.to_string() } else { format!("{n}.json") };
                        if !want.contains(&n) {
                            want.push(n);
                        }
                    }
                }
            }
        }
        out.push((path, j));
    }
    out
}

/// SyncActorProperty の中身（見出しなし）。client_sync の property が無ければ None。
pub fn sync_property_body(id: &str, props: &[PropDef]) -> Option<Vec<u8>> {
    let list: Vec<Value> = props
        .iter()
        .filter(|p| p.sync)
        .map(|p| {
            let mut c = Compound::new();
            match &p.kind {
                PKind::Int { min, max, .. } => {
                    c.insert("max", Value::Int(*max));
                    c.insert("min", Value::Int(*min));
                    c.insert("name", Value::String(p.name.clone()));
                    c.insert("type", Value::Int(0));
                }
                PKind::Float { min, max, .. } => {
                    c.insert("max", Value::Float(*max));
                    c.insert("min", Value::Float(*min));
                    c.insert("name", Value::String(p.name.clone()));
                    c.insert("type", Value::Int(1));
                }
                PKind::Bool(_) => {
                    c.insert("name", Value::String(p.name.clone()));
                    c.insert("type", Value::Int(2));
                }
                PKind::Enum(vals, _) => {
                    c.insert("enum", Value::List(8, vals.iter().map(|v| Value::String(v.clone())).collect()));
                    c.insert("name", Value::String(p.name.clone()));
                    c.insert("type", Value::Int(3));
                }
            }
            Value::Compound(c)
        })
        .collect();
    if list.is_empty() {
        return None;
    }
    let mut root = Compound::new();
    root.insert("properties", Value::List(10, list));
    root.insert("type", Value::String(id.to_string()));
    Some(crate::proto::nbt::to_bytes(Enc::Network, &root))
}

/// AvailableActorIdentifiers の中身（見出しなし）: バニラの一覧に独自モブを足す。
pub fn actor_identifiers_body(defs: &[EntityDef], order: &[String]) -> Vec<u8> {
    let base = crate::data::vanilla().bds.get(&119).map(|b| b.to_vec()).unwrap_or_default();
    let Ok(mut root) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&base), Enc::Network) else { return base };
    let Some(Value::List(_, list)) = root.get("idlist").cloned() else { return base };
    let by_id: HashMap<&str, &EntityDef> = defs.iter().map(|d| (d.id.as_str(), d)).collect();
    let mut list: Vec<Value> = list;
    let vanilla_rid = |list: &[Value], id: &str| -> Option<i64> {
        list.iter().find_map(|v| if let Value::Compound(c) = v { (c.str("id") == Some(id)).then(|| c.int("rid")).flatten() } else { None })
    };
    // 番号の無い（257 以上の）バニラ（minecraft:player）がパックで上書きされたら、付け直す
    let mut next = 257i32;
    for id in order {
        let Some(d) = by_id.get(id.as_str()) else { continue };
        match vanilla_rid(&list, id) {
            Some(r) if r < 257 => continue,
            Some(_) => {
                list.retain(|v| !matches!(v, Value::Compound(c) if c.str("id") == Some(id.as_str())));
            }
            None => {}
        }
        let mut c = Compound::new();
        c.insert("bid", Value::String("minecraft:".into()));
        c.insert("hasspawnegg", Value::Byte(d.spawnable as i8));
        c.insert("id", Value::String(id.clone()));
        c.insert("rid", Value::Int(next));
        c.insert("summonable", Value::Byte(d.summonable as i8));
        list.push(Value::Compound(c));
        next += 1;
    }
    root.insert("idlist", Value::List(10, list));
    crate::proto::nbt::to_bytes(Enc::Network, &root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inc_and_props() {
        assert_eq!(parse_inc("q.property('karoearth:sl_attack_sequence') < 65535 ? q.property('karoearth:sl_attack_sequence') + 1 : 0", "karoearth:sl_attack_sequence"), Some(65535));
        assert_eq!(parse_inc("q.property('a') + 1", "a"), None);
        let j: J = serde_json::from_str(
            r#"{"minecraft:entity":{"description":{"identifier":"t:x","is_spawnable":true,"properties":{
              "b:z":{"type":"bool","default":true,"client_sync":true},
              "a:y":{"type":"int","range":[0,9],"default":3,"client_sync":true},
              "c:f":{"type":"float","range":[-1.5,2],"default":0.5,"client_sync":true},
              "d:e":{"type":"enum","values":["p","q"],"default":"q","client_sync":true},
              "e:n":{"type":"int","range":[0,1],"default":0}}},
              "component_groups":{"g":{"minecraft:health":{"value":5},"minecraft:variant":{"value":2}}},
              "components":{"minecraft:health":{"value":10,"max":10},"minecraft:movement":{"value":0.3}},
              "events":{"minecraft:entity_spawned":{"add":{"component_groups":["g"]},"set_property":{"a:y":"q.property('a:y') < 9 ? q.property('a:y') + 1 : 0"}},
                        "f":{"filters":{"test":"bool_property","domain":"b:z","value":false},"remove":{"component_groups":["g"]}}}}}"#,
        )
        .unwrap();
        let d = parse_entity(&j).unwrap();
        assert_eq!(d.props.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a:y", "b:z", "c:f", "d:e", "e:n"]);
        assert_eq!(d.props[3].net_index, 3);
        assert!(!d.props[4].sync);
        assert_eq!(d.default_props(), vec![PVal::I(3), PVal::I(1), PVal::F(0.5), PVal::I(1), PVal::I(0)]);
        let c = d.comps(&[0]);
        assert_eq!(c.health, Some((5.0, 5.0)));
        assert_eq!(c.movement, Some(0.3));
        assert_eq!(c.variant, Some(2));
        let ev = &d.events["minecraft:entity_spawned"];
        assert_eq!(ev.add, vec![0]);
        assert!(matches!(ev.set[0], (0, SetVal::Inc(9))));
        assert!(matches!(&d.events["f"].filter, Some(Filter::T(t)) if t.prop == Some(1) && t.val == crate::game::bp::filter::Val::B(false)));
        // SyncActorProperty は client_sync の 4 つだけ
        let b = sync_property_body(&d.id, &d.props).unwrap();
        let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&b), Enc::Network).unwrap();
        assert!(matches!(c.get("properties"), Some(Value::List(10, l)) if l.len() == 4));
    }
}
