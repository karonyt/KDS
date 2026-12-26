//! 行動パックの独自モブ（addon_entities.rs で読んだもの）を、バニラと同じモブ（MobDef）として動かす。出来事・filters・Molang・センサーはここ、
//! 振る舞い（behavior.*）と世界とのやり取り（狙う・殴る・出す・変わる）は custom_ai.rs。
//!
//! - 表: build が base + 足した component_groups から MobDef を作る。組み合わせごとに 1 度だけ作って使い回す
//!   （def_for。作ったものは止めるまで持つ。組み合わせはパックの出来事で決まるので数は限られる）。
//!   重ねる順は component_groups の番号の順（BDS の「足した順」とは、同じ値を 2 つのかたまりが持つときだけ違う）。
//! - 出来事（BDS と同じ）: filters・remove → add・set_property（Molang の木）・sequence・randomize・first_valid・trigger（誰に）・
//!   queue_command（次の tick にコマンドとして実行。commands::tick が take_commands で取り出す）・emit_vibration・reset_target。
//!   自分以外への trigger は溜めて、custom_ai::world_tick で相手に起こす。
//! - filters・Molang は読み込みのときに木にしてある（bp/filter.rs・bp/molang.rs）。答えは Snap（モブ・人の写し）と Wd（世界）から出す。
//! - ScriptAPI が動いていないときだけ、damage_sensor が全部止めて on_damage の出来事だけを出すモブ（体力をスクリプトが扱う
//!   Earth のハンターのモブなど）はダメージを通す（倒せるように）。スクリプトが動いていれば BDS と同じく止める。

use super::defs::{Brain, MobDef};
use super::{Mob, PlayerView};
use crate::game::addon_entities::{Comps, EntityDef, Ev, PKind, PVal, SetVal};
use crate::game::bp::entity::{flag, On, Trig};
use crate::game::bp::filter::{FEnv, Subj, Test, Val, F, T};
use crate::game::bp::molang::{self, Env, Expr, Scope, Sym, Q, V};
use crate::game::items::Rng;
use crate::game::session::Shared;
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::game::players::Outbox;
use crate::proto::nbt::{Compound, Value};
use std::cell::RefCell;
use std::collections::HashMap;

pub fn entity(i: u32) -> Option<&'static EntityDef> {
    crate::game::addon::get().and_then(|a| a.entities.get(i as usize))
}

/// 相手（人かモブ）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    P(ConnId),
    M(u64),
}

/// 独自モブだけが持つ、動いている間の状態（Mob.bpx）
#[derive(Default, Clone, Debug)]
pub struct St {
    /// v.* の変数
    pub vars: Vec<(Sym, V)>,
    /// 狙っているモブ（人は Mob.ai.target）
    pub prey: Option<u64>,
    /// 最後に殴ってきた相手と時刻（age）・その傷の原因
    pub hurt_by: Option<(Id, u64)>,
    /// 最後に傷を受けた時刻（age。相手のいない傷も）
    pub hurt_at: u64,
    pub last_cause: &'static str,
    /// 今動いている振る舞いの番号（X.goals）
    pub cur: Option<u8>,
    /// 振る舞いごとの次の時刻（age）など
    pub goal_t: Vec<u64>,
    pub goal_t2: Vec<u64>,
    /// send_event の相手（モブ）と、送った sequence の印（custom_ai/extra.rs）
    pub send_to: Option<u64>,
    pub send_done: u32,
    /// 鐘が鳴った時刻（age。behavior.hide）
    pub alarm_at: u64,
    /// dragon* の今の段階（DragonPhase の番号）と、その段階に入った時刻
    pub dragon: u8,
    pub dragon_at: u64,
    /// 触るの次にしてよい時（age）
    pub interact_at: u64,
    /// spawn_entity の次の時刻（age）。使い切ったら u64::MAX
    pub spawn_at: Vec<u64>,
    /// transformation の時刻（age）
    pub transform_at: Option<u64>,
    /// 息（tick）
    pub air: i32,
    /// 乾いている tick
    pub dry: u32,
    /// 怒りの終わり（age）
    pub angry_until: u64,
    /// 家（出てきた所）
    pub home: Option<[f32; 3]>,
    pub sitting: bool,
    /// 前の tick に相手がいたか（on_target_acquired・on_target_escape）
    pub had_target: bool,
    /// target_nearby_sensor の内側にいたか
    pub ts_inside: Option<bool>,
    /// scheduler の次に見る時刻（age。0 = まだ決めていない）
    pub sched_at: u64,
    /// teleport の次に跳ぶ時刻（age）
    pub tp_at: u64,
    /// boostable の (終わりの age, 速さの倍)・dash_action の次に使える age
    pub boost: (u64, f32),
    pub dash_at: u64,
    /// giveable・bribeable の次に受け取れる age・最後に bribe された age（0 = まだ）
    pub give_at: u64,
    pub bribed_at: u64,
    /// genetics の (main, hidden)（遺伝子の順）と、birth_event を起こしたか
    pub genes: Vec<(i32, i32)>,
    pub genes_done: bool,
    /// trust で信じる人（runtime id）・anger_level の人ごとの怒り・heartbeat の次の age
    pub trusted: Vec<i64>,
    pub anger: Vec<(crate::nethernet::server::ConnId, i32)>,
    pub beat_at: u64,
    /// 12/13 の部品（custom_ai/parts.rs）: 眠っていたか（on_wake）・grows_crop で育てた数・peek の (開いている, 閉じる age)・
    /// trail の前のマス・suspect_tracking の怪しい所・flocking の一匹狼か・hide で取った場所
    pub p_asleep: bool,
    pub p_crop: i32,
    pub p_peek: (bool, u64),
    pub p_trail: Option<[i32; 3]>,
    pub p_suspect: Option<[f32; 3]>,
    pub p_loner: Option<bool>,
    /// entity_sensor の前の答え
    pub es_prev: Vec<bool>,
    /// environment_sensor の前の答え（同じ出来事を毎 tick 起こさない）
    pub env_prev: Vec<bool>,
    /// 導火線（tick。explode の fuse_lit）
    pub fuse: i32,
    /// ageable の残り（tick）
    pub grow_left: i32,
    /// 子を作った（breed）相手・繁殖の恋の残り
    pub mate: Option<u64>,
    /// ボスバーを見せている人
    pub boss_seen: Vec<ConnId>,
    pub boss_hp: f32,
    /// アニメーション
    pub anim: crate::game::bp::anim::Run,
    /// 飛び道具（撃った者・刺さった）
    pub shot_by: Option<Id>,
    pub stuck: bool,
    /// 飛び道具の速さ（体の動き（physics）には任せず、custom_ai::projectile が動かす）
    pub pvel: [f32; 3],
    /// 何もしていない tick（despawn の inactivity）
    pub idle: u32,
    /// area_attack・mob_effect の次の時刻
    pub area_at: u64,
    pub dot_at: u64,
    /// 攻撃の間隔（attack_cooldown）の終わり
    pub attack_cd_until: u64,
    /// on_equipment_changed: 前の tick の手の物の番号（-1 は空・None はまだ見ていない）
    pub equip_had: Option<i32>,
    /// 最後に効かせた spell_effects（部品が付いた・変わったときだけ効かせる）
    pub spell_last: Option<crate::game::bp::entity::SpellFx>,
    /// celebrate_hunt: 祝い終わる age（0 = 祝っていない）・次に声を出す age
    pub celebrate_until: u64,
    pub celebrate_sound_at: u64,
    /// group_size で数えた近くの仲間（自分を含む）
    pub group_count: i32,
    /// game_event_movement_tracking: 前の位置と、振動を出すまでに進んだ距離
    pub track_last: Option<[f32; 3]>,
    pub track_dist: f32,
    /// raid_trigger: 最後に見たチャンク
    pub raid_chunk: Option<(i32, i32)>,
    /// 乗せたモブを出した（addrider）
    pub rider_done: bool,
    /// 拾いに行く物の場所（bp_gear.rs が決める）
    pub pickup_at: Option<[f32; 3]>,
}

/// モブ・人の写し（filters の other・target などに使う）
#[derive(Clone, Debug)]
pub struct Snap {
    pub id: Id,
    pub pos: [f32; 3],
    pub dim: i32,
    pub height: f32,
    pub def: Option<&'static MobDef>,
    pub health: f32,
    pub max: f32,
    pub baby: bool,
    pub tamed: bool,
    pub owner: Option<i64>,
    pub variant: i32,
    pub mark: i32,
    pub skin: i32,
    pub color: i32,
    pub on_ground: bool,
    pub on_fire: bool,
    pub riding: bool,
    pub riders: i32,
    pub named: bool,
    pub persistent: bool,
    pub moving: bool,
    pub sitting: bool,
    pub leashed: bool,
    pub targetable: bool,
    /// 持っている物（人の手・モブの装備）
    pub held: String,
    pub effects: Vec<i32>,
    pub target: Option<Id>,
    /// 人の runtime id（飼い主と比べる）
    pub uid: i64,
    /// 体の向き（flocking・rotation_locked_to_vehicle）
    pub yaw: f32,
}

const PLAYER_FAM: [&str; 2] = ["player", "mob"];

impl Snap {
    /// 目の高さの点（人は 1.8 の 0.9 = 1.62）
    pub fn eye(&self) -> [f32; 3] {
        let r = self.def.map_or(0.9, |d| super::defs::head_rate(&d.id));
        [self.pos[0], self.pos[1] + self.height * r, self.pos[2]]
    }
    pub fn of_mob(m: &Mob) -> Snap {
        let d = m.def();
        Snap {
            id: Id::M(m.rid),
            pos: m.pos,
            dim: m.dim,
            height: d.height,
            def: Some(d),
            health: m.health,
            max: d.health,
            baby: m.is_baby(),
            tamed: m.tamed,
            owner: m.owner,
            variant: m.variant,
            mark: d.mark_variant.max(m.mark),
            skin: d.skin_id,
            color: m.color,
            on_ground: m.on_ground,
            on_fire: m.fire_ticks > 0,
            riding: m.mount.is_some(),
            riders: m.rider_count() as i32,
            named: m.name.is_some(),
            persistent: m.persistent,
            moving: m.vel[0].abs() + m.vel[2].abs() > 0.003,
            sitting: m.bpx.as_ref().is_some_and(|s| s.sitting),
            leashed: m.leash.is_some() || m.knot.is_some(),
            targetable: m.dead.is_none() && m.health > 0.0,
            held: String::new(),
            effects: m.effects.list.iter().map(|e| e.id).collect(),
            target: m.ai.target.map(Id::P).or(m.bpx.as_ref().and_then(|s| s.prey.map(Id::M))),
            uid: 0,
            yaw: m.yaw,
        }
    }
    pub fn of_player(p: &PlayerView) -> Snap {
        Snap {
            id: Id::P(p.id),
            pos: p.feet,
            dim: p.dim,
            height: 1.8,
            def: None,
            health: 20.0,
            max: 20.0,
            baby: false,
            tamed: false,
            owner: None,
            variant: 0,
            mark: 0,
            skin: 0,
            color: 0,
            on_ground: true,
            on_fire: false,
            riding: false,
            riders: 0,
            named: true,
            persistent: true,
            moving: false,
            sitting: false,
            leashed: false,
            targetable: p.targetable,
            held: p.held.clone(),
            effects: vec![],
            target: None,
            uid: p.rid as i64,
            yaw: p.yaw,
        }
    }
    pub fn is_family(&self, f: &str) -> bool {
        match self.def {
            Some(d) => d.families.iter().any(|x| x == f),
            None => PLAYER_FAM.contains(&f),
        }
    }
    fn has_comp(&self, s: Sym) -> bool {
        match self.def {
            Some(d) => d.bpx.as_ref().is_some_and(|x| x.comps.contains(&s)),
            None => matches!(molang::sym_str(s), "minecraft:player.level" | "minecraft:player.experience" | "minecraft:health"),
        }
    }
}

thread_local! {
    /// 動いている独自モブが見る、ほかのモブの写し（custom_ai::world_tick が毎 tick 作り直す）
    pub static SNAPS: RefCell<Vec<Snap>> = const { RefCell::new(Vec::new()) };
    /// 自分以外への出来事（相手, 出来事, 起こしたもの）。custom_ai::world_tick が起こす
    pub static DEFER: RefCell<Vec<(Id, String, Option<Id>)>> = const { RefCell::new(Vec::new()) };
}

/// queue_command の溜まり（実行者のモブ, 行, NPC の会話なら押した人の番号）。commands::tick が取り出す
static CMDS: std::sync::Mutex<Vec<(Option<Id>, String, Option<u64>)>> = std::sync::Mutex::new(Vec::new());

/// queue_command・アニメーションのコマンドを全部取り出す（commands::tick から）
pub fn take_commands() -> Vec<(Option<Id>, String, Option<u64>)> {
    let mut g = CMDS.lock().unwrap();
    if g.is_empty() {
        return vec![];
    }
    std::mem::take(&mut *g)
}

pub fn queue_cmd_pub(who: Option<Id>, line: &str) {
    queue_cmd(who, line)
}

/// NPC の会話のコマンド（ボタン・開いた・閉じた）。実行者は NPC、by は押した人の番号（スクリプトの initiator になる）
pub fn queue_npc_cmd(npc: u64, by: u64, line: &str) {
    let mut g = CMDS.lock().unwrap();
    if g.len() < 4096 {
        g.push((Some(Id::M(npc)), line.to_string(), Some(by)));
    }
}

fn queue_cmd(who: Option<Id>, line: &str) {
    let mut g = CMDS.lock().unwrap();
    if g.len() < 4096 {
        g.push((who, line.to_string(), None));
    }
}

/// 世界の様子（filters・Molang の答えに使う）。持っていないもの（sh なし）は false・0 になる
pub struct Wd<'a> {
    pub sh: Option<&'a Shared>,
    pub t: Option<&'a mut super::physics::Terrain>,
    pub players: &'a [PlayerView],
    pub other: Option<Snap>,
    pub damager: Option<Snap>,
    pub cause: Option<&'static str>,
    pub difficulty: i32,
}

impl<'a> Wd<'a> {
    pub fn none() -> Wd<'static> {
        Wd { sh: None, t: None, players: &[], other: None, damager: None, cause: None, difficulty: 2 }
    }
    pub fn sh(sh: &'a Shared) -> Wd<'a> {
        Wd { sh: Some(sh), t: None, players: &[], other: None, damager: None, cause: None, difficulty: sh.body.difficulty() }
    }
    fn time(&self) -> i64 {
        self.sh.map(|s| s.time.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(6000)
    }
    fn rain(&self) -> (bool, bool) {
        self.sh.and_then(|s| s.ws.weather.lock().ok().map(|w| (w.rain, w.thunder))).unwrap_or((false, false))
    }
}

/// 見る相手（Snap）を探す
fn snap_of(id: Id, w: &Wd) -> Option<Snap> {
    match id {
        Id::P(c) => w.players.iter().find(|p| p.id == c).map(Snap::of_player),
        Id::M(r) => SNAPS.with(|s| s.borrow().iter().find(|x| x.id == Id::M(r)).cloned()),
    }
}

/// filters と Molang の答えを出すもの（自分 = m）
pub struct MEnv<'a, 'b> {
    pub m: &'a Mob,
    pub st: &'a mut St,
    pub w: &'a mut Wd<'b>,
    pub rng: &'a mut Rng,
    me: Option<Snap>,
}

impl<'a, 'b> MEnv<'a, 'b> {
    pub fn new(m: &'a Mob, st: &'a mut St, w: &'a mut Wd<'b>, rng: &'a mut Rng) -> Self {
        MEnv { m, st, w, rng, me: None }
    }

    fn subject(&mut self, s: Subj) -> Option<Snap> {
        match s {
            Subj::Me => {
                if self.me.is_none() {
                    let mut x = Snap::of_mob(self.m);
                    x.sitting = self.st.sitting;
                    x.target = self.m.ai.target.map(Id::P).or(self.st.prey.map(Id::M));
                    self.me = Some(x);
                }
                self.me.clone()
            }
            Subj::Other | Subj::Player | Subj::Item => self.w.other.clone().or_else(|| if s == Subj::Player { self.nearest_player() } else { None }),
            Subj::Damager => self.w.damager.clone().or_else(|| self.w.other.clone()),
            Subj::Target => {
                let t = self.m.ai.target.map(Id::P).or(self.st.prey.map(Id::M))?;
                snap_of(t, self.w)
            }
            Subj::Parent => snap_of(Id::M(self.m.parent?), self.w),
            Subj::Baby | Subj::Block => None,
        }
    }

    fn nearest_player(&self) -> Option<Snap> {
        let p = self.m.pos;
        self.w.players.iter().filter(|q| q.dim == self.m.dim).min_by(|a, b| d2(a.feet, p).total_cmp(&d2(b.feet, p))).map(Snap::of_player)
    }

    fn block_at(&mut self, p: [i32; 3]) -> Option<&'b str> {
        let sh = self.w.sh?;
        let t = self.w.t.as_mut()?;
        let h = t.block(sh, p);
        sh.blocks.by_hash(h).map(|b| b.name.as_str())
    }

    fn in_water(&mut self, s: &Snap) -> bool {
        match (self.w.sh, self.w.t.as_mut()) {
            (Some(sh), Some(t)) => super::physics::in_water(t, sh, s.pos, s.height),
            _ => false,
        }
    }
    fn in_lava(&mut self, s: &Snap) -> bool {
        match (self.w.sh, self.w.t.as_mut()) {
            (Some(sh), Some(t)) => super::physics::in_lava(t, sh, s.pos),
            _ => false,
        }
    }
    fn sky_top(&mut self, s: &Snap) -> Option<i32> {
        let sh = self.w.sh?;
        let t = self.w.t.as_mut()?;
        Some(t.sky_top(sh, s.pos[0].floor() as i32, s.pos[2].floor() as i32))
    }
    fn biome_tags(&self, s: &Snap) -> &'static [String] {
        self.w.sh.and_then(|sh| super::spawn::biome_tags_at(sh, [s.pos[0].floor() as i32, s.pos[1].floor() as i32, s.pos[2].floor() as i32])).unwrap_or(&[])
    }
    fn item_name(&self, id: i16) -> Option<String> {
        let sh = self.w.sh?;
        sh.tables.info(id).map(|i| i.name.clone())
    }
    fn held_of(&self, s: &Snap) -> String {
        if !s.held.is_empty() {
            return s.held.clone();
        }
        if s.id == Id::M(self.m.rid) {
            if let Some(st) = &self.m.equipment {
                return self.item_name(st.id).unwrap_or_default();
            }
        }
        String::new()
    }
}

pub(super) fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

impl FEnv for MEnv<'_, '_> {
    fn get(&mut self, t: &Test) -> Option<Val> {
        let s = self.subject(t.subj)?;
        let text = molang::sym_str(t.val.s());
        let b = |x: bool| Some(Val::B(x));
        let n = |x: f32| Some(Val::N(x));
        let tod = || (self.w.time().rem_euclid(24000)) as f32;
        match t.t {
            T::IsFamily => b(s.is_family(text)),
            T::HasComponent => b(s.has_comp(t.val.s())),
            // 人のタグはここでは見えないので「持っていない」。前は先に Shared を求めて、無いと（damage_sensor の sense は Shared なしで呼ぶ）
            // テストごと「分からない」＝偽になり、カジノの台・ディーラーの「adminmode でない人の傷は止める」が効かず、
            // 遊ぶたびに殴られて体力が減り、倒れて消えていた（12/21 Earth のカジノ: BDS 87 体のうち 39 体が消えた・残りも体力が減っていた）
            T::HasTag => b(match s.id {
                Id::M(r) => {
                    let sh: &Shared = match self.w.sh {
                        Some(x) => x,
                        None => crate::script::shared()?,
                    };
                    sh.ws.entity_tags.lock().ok().is_some_and(|g| g.get(&r).is_some_and(|v| v.iter().any(|x| x == text)))
                }
                Id::P(_) => false,
            }),
            T::HasEquipment | T::HasEquipmentTag => {
                let h = self.held_of(&s);
                let want = crate::game::bp::entity::item_name(text);
                b(!h.is_empty() && (h == want || h == text))
            }
            T::HasMobEffect => {
                if text.is_empty() {
                    return b(!s.effects.is_empty());
                }
                b(crate::game::effects::id_of(text).is_some_and(|i| s.effects.contains(&i)))
            }
            T::HasAbility => b(match text {
                "instabuild" | "invulnerable" | "mayfly" | "flying" => !s.targetable && s.def.is_none(),
                _ => false,
            }),
            T::HasDamage => {
                let c = self.w.cause?;
                b(text == c || (text == "fatal" && self.m.health <= 0.0) || cause_alias(text) == c)
            }
            T::HasProperty => b(t.prop.is_some() && s.id == Id::M(self.m.rid)),
            T::HasBiomeTag => b(self.biome_tags(&s).iter().any(|x| x == text)),
            T::IsBiome => b(self.biome_tags(&s).iter().any(|x| x == text)),
            T::IsBlock => b(self.block_at([s.pos[0].floor() as i32, s.pos[1].floor() as i32, s.pos[2].floor() as i32]).is_some_and(|x| x == crate::game::bp::entity::item_name(text))),
            T::IsVariant => n(s.variant as f32),
            T::IsMarkVariant => n(s.mark as f32),
            T::IsSkinId => n(s.skin as f32),
            T::IsColor => b(COLORS.iter().position(|c| *c == text).is_some_and(|i| i as i32 == s.color)),
            T::IsDifficulty => b(["peaceful", "easy", "normal", "hard"].iter().position(|x| *x == text).is_some_and(|i| i as i32 == self.w.difficulty)),
            T::IsGameRule => {
                let sh = self.w.sh?;
                let dom = molang::sym_str(t.domain);
                let v = sh.body.gamerules.bool(&dom.to_ascii_lowercase());
                return Some(Val::B(v == t.val.b()));
            }
            T::Weather | T::WeatherAtPosition => {
                let (r, th) = self.w.rain();
                b(match text {
                    "clear" => !r,
                    "rain" | "precipitation" => r && !th,
                    "thunderstorm" => th,
                    _ => false,
                })
            }
            T::IsTemperatureType => b(false),
            T::InBlock => b(self.block_at([s.pos[0].floor() as i32, s.pos[1].floor() as i32, s.pos[2].floor() as i32]).is_some_and(|x| x == crate::game::bp::entity::item_name(text))),
            T::IsControllingPassengerFamily | T::IsVehicleFamily => b(false),
            T::IsRidingSelf => b(false),
            T::IsLeashedTo => b(s.leashed),
            T::Trusts => b(false),
            T::IsOwner => {
                let me = self.subject(Subj::Me)?;
                let other = self.w.other.clone()?;
                b(me.owner.is_some_and(|o| o == other.uid && other.def.is_none()))
            }
            T::IsTarget => {
                let me = self.subject(Subj::Me)?;
                let other = self.w.other.clone()?;
                b(me.target == Some(other.id))
            }
            T::HasSilkTouch | T::ActorHasItemWithEnchantmentInSlot | T::HasSameEquipmentInSlotAs => b(false),
            T::HasDamagedEquipment => {
                // 自分の物だけ見る（domain: hand・armor・any。value の名前の物が傷んでいるか）
                if s.id != Id::M(self.m.rid) {
                    return b(false);
                }
                let want = crate::game::bp::entity::item_name(text);
                let dom = molang::sym_str(t.domain);
                let mut items: Vec<&crate::game::items::Stack> = Vec::new();
                if matches!(dom, "hand" | "any" | "") {
                    items.extend(self.m.equipment.as_ref());
                }
                if matches!(dom, "armor" | "any" | "") {
                    items.extend(self.m.gear.as_ref().into_iter().flat_map(|g| g.armor.iter().flatten()));
                    items.extend(self.m.decor.as_ref());
                }
                let sh = self.w.sh?;
                b(items.iter().any(|it| {
                    let n = sh.tables.name(it.id);
                    (n == want || n == text) && crate::game::enchant::damage(it) > 0
                }))
            }
            T::WasLastHurtBy => b(self.st.hurt_by.is_some_and(|h| h.0 == s.id)),
            // 独自モブはクリーキングの心臓に結ばれない
            T::IsBoundToCreakingHeart => b(false),
            T::HomeDistance => {
                if s.id != Id::M(self.m.rid) {
                    return None;
                }
                let h = self.st.home?;
                n(d2(h, s.pos).sqrt())
            }
            T::IsDaytime => {
                let x = tod();
                b(!(13000.0..23000.0).contains(&x))
            }
            T::IsUnderwater => {
                let eye = s.eye();
                b(match (self.w.sh, self.w.t.as_mut()) {
                    (Some(sh), Some(tt)) => tt.is_water(sh, [eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32]),
                    _ => false,
                })
            }
            T::InWater | T::InContactWithWater => b(self.in_water(&s)),
            T::InWaterOrRain => {
                let (r, _) = self.w.rain();
                let sky = self.sky_top(&s).is_some_and(|y| s.pos[1] as i32 > y);
                b(self.in_water(&s) || (r && sky))
            }
            T::InLava => b(self.in_lava(&s)),
            T::OnGround => b(s.on_ground),
            T::OnFire | T::TakingFireDamage => b(s.on_fire),
            T::OnHotBlock => b(self.block_at([s.pos[0].floor() as i32, s.pos[1].floor() as i32 - 1, s.pos[2].floor() as i32]).is_some_and(|x| matches!(x, "minecraft:magma" | "minecraft:campfire" | "minecraft:soul_campfire"))),
            T::OnLadder => b(self.block_at([s.pos[0].floor() as i32, s.pos[1].floor() as i32, s.pos[2].floor() as i32]).is_some_and(|x| x.contains("ladder") || x.contains("vine"))),
            T::IsUnderground => b(self.sky_top(&s).is_some_and(|y| (s.pos[1] as i32) < y)),
            T::IsSnowCovered => b(self.biome_tags(&s).iter().any(|x| x == "frozen" || x == "cold")),
            T::InNether => b(s.dim == 1),
            T::InOverworld => b(s.dim == 0),
            T::InEnd => b(s.dim == 2),
            T::IsBaby => b(s.baby),
            T::IsTamed => b(s.tamed),
            T::IsSitting => b(s.sitting),
            T::IsSleeping | T::IsSneaking | T::IsSneakHeld | T::IsSprinting | T::IsClimbing => b(false),
            T::IsMoving => b(s.moving),
            T::IsRiding => b(s.riding),
            T::IsLeashed => b(s.leashed),
            T::IsPersistent => b(s.persistent),
            T::IsPanicking => b(s.id == Id::M(self.m.rid) && self.m.ai.panic_until > self.m.age),
            T::IsAvoidingMobs => b(false),
            T::IsNavigating => b(s.id == Id::M(self.m.rid) && self.m.ai.goal.is_some()),
            T::IsMissingHealth => b(s.health < s.max),
            T::IsRaider => b(s.is_family("raider")),
            T::InCaravan | T::IsInVillage | T::HasTradeSupply | T::HasContainerOpen | T::IsJumpGoalActive => b(false),
            T::HasNametag => b(s.named),
            T::HasTarget => b(s.target.is_some()),
            T::HasRangedWeapon => {
                let h = self.held_of(&s);
                b(h.ends_with("bow") || h.ends_with("crossbow") || h.ends_with("trident"))
            }
            T::AllSlotsEmpty => b(self.held_of(&s).is_empty()),
            T::AnySlotEmpty => b(true),
            T::IsVisible => b(!s.effects.contains(&crate::game::effects::id_of("invisibility").unwrap_or(-1))),
            T::IsWaterlogged | T::IsAltitudeOk => b(false),
            T::IsAngry => b(s.id == Id::M(self.m.rid) && (self.st.angry_until > self.m.age || self.m.ai.angry_until > self.m.age)),
            T::RiderCount => n(s.riders as f32),
            T::DistanceToNearestPlayer => {
                let p = s.pos;
                n(self.w.players.iter().filter(|q| q.dim == s.dim).map(|q| d2(q.feet, p)).fold(f32::MAX, f32::min).sqrt())
            }
            T::TargetDistance => {
                let tgt = self.subject(Subj::Target)?;
                n(d2(tgt.pos, s.pos).sqrt())
            }
            T::OwnerDistance => {
                let o = s.owner?;
                let p = self.w.players.iter().find(|q| q.rid as i64 == o)?;
                n(d2(p.feet, s.pos).sqrt())
            }
            T::ActorHealth => n(s.health),
            T::IsAltitude => n(s.pos[1]),
            T::IsBrightness | T::LightLevel => {
                let sky = self.sky_top(&s).map(|y| (s.pos[1] as i32) > y).unwrap_or(true);
                let l = if sky { crate::game::mobs::spawn::sky_level(self.w.time(), self.w.rain().0) as f32 } else { 0.0 };
                n(if t.t == T::IsBrightness { l / 15.0 } else { l })
            }
            T::IsTemperatureValue => n(0.8),
            T::HourlyClockTime => n(tod()),
            T::ClockTime => n(tod() / 24000.0),
            T::MoonPhase => n(((self.w.time() / 24000).rem_euclid(8)) as f32),
            T::MoonIntensity => n(1.0 - ((self.w.time() / 24000).rem_euclid(8) as f32 - 4.0).abs() / 4.0),
            T::RandomChance => {
                let v = t.val.n().max(1.0) as u64;
                return Some(Val::B(self.rng.next() % v == 0));
            }
            T::YRotation => n(self.m.yaw),
            T::InactivityTimer => n(self.st.idle as f32 / 20.0),
            T::RedstoneStrength => n(0.0),
            T::IsBlockProperty => b(false),
            T::BoolProperty | T::IntProperty | T::FloatProperty | T::EnumProperty => {
                // property は自分のもの（ほかのモブの property は見えない）
                if s.id != Id::M(self.m.rid) {
                    return None;
                }
                let v = *self.m.props.get(t.prop? as usize)?;
                Some(match (t.t, v) {
                    (T::BoolProperty, PVal::I(x)) => Val::B(x != 0),
                    (_, PVal::I(x)) => Val::N(x as f32),
                    (_, PVal::F(x)) => Val::N(x),
                })
            }
            T::Unknown => None,
        }
    }
}

const COLORS: [&str; 16] = ["white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "silver", "cyan", "purple", "blue", "brown", "green", "red", "black"];

/// has_damage の名前と、karo の傷の原因の名前の違い
fn cause_alias(s: &str) -> &'static str {
    match s {
        "attack" | "entity_attack" => "entity_attack",
        "projectile" => "projectile",
        "fall" => "fall",
        "fire" | "fire_tick" => "fire",
        "lava" => "lava",
        "drowning" => "drowning",
        "suffocation" => "suffocation",
        "magic" => "magic",
        "wither" => "wither",
        "entity_explosion" | "block_explosion" => "entity_explosion",
        "void" => "void",
        "contact" => "contact",
        "freezing" => "freezing",
        "lightning" => "lightning",
        "override" => "override",
        _ => "",
    }
}

impl Env for MEnv<'_, '_> {
    fn query(&mut self, q: Q, a: &[V]) -> V {
        let m = self.m;
        let st = &*self.st;
        let s = |x: &str| V::S(molang::sym(x));
        let n = V::N;
        let bv = V::from;
        match q {
            Q::Property | Q::HasProperty => {
                let Some(V::S(name)) = a.first().copied() else { return n(0.0) };
                let Some(e) = m.def().custom.and_then(entity) else { return n(0.0) };
                let pn = molang::sym_str(name);
                let Some(i) = e.prop_index(pn) else { return n(0.0) };
                if q == Q::HasProperty {
                    return bv(true);
                }
                match (m.props.get(i as usize), &e.props[i as usize].kind) {
                    (Some(PVal::I(x)), PKind::Enum(vals, _)) => vals.get(*x as usize).map(|v| s(v)).unwrap_or(n(0.0)),
                    (Some(PVal::I(x)), _) => n(*x as f32),
                    (Some(PVal::F(x)), _) => n(*x),
                    _ => n(0.0),
                }
            }
            Q::IsBaby => bv(m.is_baby()),
            Q::IsAdult => bv(!m.is_baby()),
            Q::Variant => n(m.variant as f32),
            Q::MarkVariant => n(m.def().mark_variant.max(m.mark) as f32),
            Q::SkinId => n(m.def().skin_id as f32),
            Q::Color => n(m.color as f32),
            Q::Color2 => n(m.def().bpx.as_ref().and_then(|x| x.color2).unwrap_or(0) as f32),
            Q::Health => n(m.health),
            Q::MaxHealth => n(m.def().health),
            Q::IsOnGround => bv(m.on_ground),
            Q::IsInWater | Q::IsInContactWithWater | Q::HeadIsInWater => {
                let sn = Snap::of_mob(m);
                bv(self.in_water(&sn))
            }
            Q::IsInWaterOrRain => {
                let sn = Snap::of_mob(m);
                bv(self.in_water(&sn) || self.w.rain().0)
            }
            Q::IsInLava => {
                let sn = Snap::of_mob(m);
                bv(self.in_lava(&sn))
            }
            Q::IsOnFire => bv(m.fire_ticks > 0),
            Q::IsAlive => bv(m.dead.is_none() && m.health > 0.0),
            Q::HasTarget => bv(m.ai.target.is_some() || st.prey.is_some()),
            Q::IsAngry => bv(st.angry_until > m.age || m.ai.angry_until > m.age),
            Q::IsTamed => bv(m.tamed),
            Q::IsSaddled => bv(m.saddled),
            Q::IsSitting => bv(st.sitting),
            Q::IsSheared => bv(m.sheared),
            Q::IsCharged | Q::IsPowered => bv(m.def().bpx.as_ref().is_some_and(|x| x.flags & flag::CHARGED != 0)),
            Q::IsChested => bv(m.chested),
            Q::IsMoving => bv(m.vel[0].abs() + m.vel[2].abs() > 0.003),
            Q::IsRiding => bv(m.mount.is_some()),
            Q::HasRider => bv(m.rider.is_some()),
            Q::RiderCount => n(m.rider_count() as f32),
            Q::IsLeashed => bv(m.leash.is_some() || m.knot.is_some()),
            Q::LifeTime => n(m.age as f32 / 20.0),
            Q::TimeOfDay => n((self.w.time().rem_euclid(24000)) as f32 / 24000.0),
            Q::Day => n((self.w.time() / 24000) as f32),
            Q::MoonPhase => n(((self.w.time() / 24000).rem_euclid(8)) as f32),
            Q::LastHitByPlayer => bv(m.last_player_hit.is_some_and(|(_, at, _)| m.age < at + 100)),
            Q::Position => {
                let ax = a.first().map(|v| v.n() as usize).unwrap_or(0).min(2);
                n(m.pos[ax])
            }
            Q::PositionDelta => {
                let ax = a.first().map(|v| v.n() as usize).unwrap_or(0).min(2);
                n(m.vel[ax])
            }
            Q::BodyYRotation => n(m.yaw),
            Q::BodyXRotation => n(m.pitch),
            Q::HeadYRotation => n(m.head_yaw),
            Q::GroundSpeed => n((m.vel[0] * m.vel[0] + m.vel[2] * m.vel[2]).sqrt() * 20.0),
            Q::VerticalSpeed => n(m.vel[1] * 20.0),
            Q::Scoreboard => {
                let (Some(sh), Some(V::S(obj))) = (self.w.sh, a.first().copied()) else { return n(0.0) };
                let key = format!("#{}", m.rid);
                n(sh.ws.scoreboard.lock().ok().and_then(|b| b.objective(molang::sym_str(obj)).and_then(|x| x.scores.get(&key).copied())).unwrap_or(0) as f32)
            }
            Q::HasOwner => bv(m.owner.is_some()),
            Q::IsNameAny => {
                let nm = m.name.as_deref().unwrap_or("");
                bv(a.iter().any(|v| matches!(v, V::S(x) if molang::sym_str(*x) == nm)))
            }
            Q::IsItemNameAny | Q::GetEquippedItemName | Q::EquippedItemAnyTag | Q::EquippedItemAllTag => {
                let held_s = m.equipment.as_ref().and_then(|s| self.item_name(s.id)).unwrap_or_default();
                let held = held_s.as_str();
                if q == Q::GetEquippedItemName {
                    return s(held.strip_prefix("minecraft:").unwrap_or(held));
                }
                bv(!held.is_empty() && a.iter().any(|v| matches!(v, V::S(x) if { let w = molang::sym_str(*x); w == held || crate::game::bp::entity::item_name(w) == held })))
            }
            Q::EquipmentCount => n(m.equipment.is_some() as i32 as f32),
            Q::HasAnyFamily => bv(a.iter().any(|v| matches!(v, V::S(x) if m.def().families.iter().any(|f| f == molang::sym_str(*x))))),
            Q::AllTags | Q::AnyTag => {
                let Some(sh) = self.w.sh else { return n(0.0) };
                let g = sh.ws.entity_tags.lock().ok();
                let tags = g.as_ref().and_then(|g| g.get(&m.rid));
                let has = |x: &V| matches!(x, V::S(t) if tags.is_some_and(|v| v.iter().any(|y| y == molang::sym_str(*t))));
                bv(if q == Q::AllTags { a.iter().all(has) } else { a.iter().any(has) })
            }
            Q::HadComponentGroup => {
                let Some(V::S(g)) = a.first().copied() else { return n(0.0) };
                let Some(e) = m.def().custom.and_then(entity) else { return n(0.0) };
                bv(e.group_index(molang::sym_str(g)).is_some_and(|i| m.groups.contains(&i)))
            }
            Q::IsUsingItem | Q::IsSneaking | Q::IsSprinting | Q::IsSwimming | Q::IsJumping | Q::IsGliding | Q::IsSleeping | Q::OutOfControl | Q::IsDelayedAttacking | Q::IsCasting
            | Q::IsRoaring | Q::IsAvoidingMobs | Q::IsEating | Q::IsGrazing | Q::IsIllagerCaptain | Q::IsLevitating | Q::IsSnowCovered | Q::IsInUi | Q::IsEnchanted | Q::IsAttached => bv(false),
            Q::IsBreathing => bv(true),
            Q::IsStackable => bv(m.def().bpx.as_ref().is_some_and(|x| x.flags & flag::STACKABLE != 0)),
            Q::HasBiomeTag => {
                let sn = Snap::of_mob(m);
                let tags = self.biome_tags(&sn);
                bv(a.iter().any(|v| matches!(v, V::S(x) if tags.iter().any(|t| t == molang::sym_str(*x)))))
            }
            Q::Difficulty => n(self.w.difficulty as f32),
            Q::IsNight => bv((13000..23000).contains(&self.w.time().rem_euclid(24000))),
            Q::IsDay => bv(!(13000..23000).contains(&self.w.time().rem_euclid(24000))),
            Q::Weather => n(match self.w.rain() {
                (true, true) => 2.0,
                (true, false) => 1.0,
                _ => 0.0,
            }),
            Q::CardinalFacing2d => n(((m.yaw.rem_euclid(360.0) + 45.0) / 90.0).floor().rem_euclid(4.0)),
            Q::ModifiedDistanceMoved => n(m.age as f32 * 0.1),
            Q::Scale => n(m.def().scale),
            Q::AngerLevel => n(if m.def().bpx.as_deref().is_some_and(|x| x.anger.is_some()) {
                st.anger.iter().map(|a| a.1).max().unwrap_or(0) as f32
            } else if st.angry_until > m.age {
                80.0
            } else {
                0.0
            }),
            Q::ActorCount => n(SNAPS.with(|s| s.borrow().len()) as f32),
            Q::ServerMemoryTier => n(4.0),
            Q::Distance => n(self.nearest_player().map(|p| d2(p.pos, m.pos).sqrt()).unwrap_or(0.0)),
            Q::AllAnimationsFinished | Q::AnyAnimationFinished => bv(true),
            Q::AnimTime | Q::PlayerLevel | Q::InventorySlotCount | Q::CountItem | Q::TargetXRotation | Q::TargetYRotation | Q::Heightmap | Q::AboveTopSolid | Q::BlockProperty | Q::BlockState
            | Q::HasBlockProperty | Q::HasBlockState | Q::BlockNeighborHasAnyTag | Q::BlockHasAnyTag | Q::Unknown => n(0.0),
            // query.noise は molang.rs の val が答える
            Q::Noise => n(0.0),
        }
    }
    fn var(&mut self, sc: Scope, name: Sym) -> Option<V> {
        match sc {
            Scope::Var => self.st.vars.iter().find(|x| x.0 == name).map(|x| x.1),
            Scope::Temp => self.st.vars.iter().find(|x| x.0 == name).map(|x| x.1),
            Scope::Ctx => None,
        }
    }
    fn set_var(&mut self, _sc: Scope, name: Sym, v: V) {
        if let Some(x) = self.st.vars.iter_mut().find(|x| x.0 == name) {
            x.1 = v;
        } else if self.st.vars.len() < 256 {
            self.st.vars.push((name, v));
        }
    }
    fn random(&mut self) -> f32 {
        self.rng.f32()
    }
}

// ---- 表 ----

/// 独自モブの表（base に groups を重ねる）
pub fn build(e: &EntityDef, idx: u32, groups: &[u16]) -> MobDef {
    let c = e.comps(groups);
    let families = c.families.clone().unwrap_or_default();
    let has = |n: &str| families.iter().any(|x| x == n);
    let brain = brain_of(&c);
    let (gravity, collide) = c.physics.unwrap_or((true, true));
    let (width, height) = c.collision.unwrap_or((0.6, 1.8));
    // minecraft:health が無いときは 20（BDS 1.26.70.3。スクリプトの上限は float の最大）
    let (init, max) = c.health.unwrap_or((20.0, 20.0));
    let category = if has("monster") {
        "monster".to_string()
    } else if !e.category.is_empty() {
        e.category.clone()
    } else {
        "creature".to_string()
    };
    let stroll = c.stroll.unwrap_or(0.0);
    let x = &c.x;
    let mut bx = c.x.clone();
    // 振る舞いは優先の順（同じなら書いた順）
    bx.goals.sort_by_key(|g| g.prio);
    bx.piston = c.piston_pushable;
    let ride = x.rideable.as_ref().map(|r| super::defs::RideDef {
        seat: r.seats.first().copied().unwrap_or([0.0, 1.0, 0.0]),
        control: if x.input_ground == Some(true) {
            super::defs::Control::Ground
        } else if let Some(items) = x.item_control.as_ref().and_then(|v| v.first()) {
            super::defs::Control::Item(items.clone())
        } else {
            super::defs::Control::None
        },
        saddle: false,
        seats: if r.seat_list.is_empty() { vec![super::defs::Seat { pos: [0.0, 1.0, 0.0], min: 0, max: r.seat_count as u8, lock: None, rotate: None, rotate_fam: None }] } else { r.seat_list.clone() },
        seat_count: r.seat_count,
        families: r.families.clone(),
    });
    let retaliate = brain == Brain::Melee && !c.target.as_ref().is_some_and(|t| t.players) && c.hurt_by == Some(true);
    MobDef {
        id: e.id.clone(),
        category,
        summonable: e.summonable,
        health: max.max(1.0),
        init_health: init.clamp(1.0, max.max(1.0)),
        health_range: None,
        spawn_random: Vec::new(),
        baby_spawn: 0.0,
        xp_equip: None,
        speed: c.movement.unwrap_or(0.0),
        speed_range: None,
        width,
        height,
        attack: c.attack.unwrap_or(0.0),
        xp: c.xp.unwrap_or((0, 0)),
        burns: c.burns.unwrap_or(false),
        fire_immune: c.fire_immune.unwrap_or(false),
        kb_resist: c.kb_resist.unwrap_or(0.0),
        follow: c.target.as_ref().map(|t| t.range).filter(|r| *r > 0.0).or(c.follow_range).unwrap_or(16.0),
        stroll,
        panic: c.panic.unwrap_or(0.0),
        hostile: matches!(brain, Brain::Melee | Brain::Ranged | Brain::Exploder) && !retaliate,
        melee_speed: c.melee.as_ref().map(|m| m.speed).unwrap_or(1.0),
        ranged: c.ranged.map(|(lo, hi, r)| (c.shooter.clone().unwrap_or_else(|| "minecraft:arrow".into()), lo, hi, r)),
        explode: c.explode,
        inventory: c.inventory.clone(),
        swell: (2.5, 6.0),
        teleport: false,
        angry_speed: c.movement.unwrap_or(0.0),
        loot: c.loot.clone(),
        equipment: c.equipment.clone(),
        gear: None,
        shear: None,
        sheared_loot: None,
        lays: None,
        color: x.color,
        avoid_water: x.nav.is_some_and(|n| n.1),
        brain,
        undead: has("undead"),
        arthropod: has("arthropod"),
        custom: Some(idx),
        gravity,
        collide,
        flies: c.can_fly == Some(true) || !gravity || x.nav.is_some_and(|n| n.2),
        climbs: c.can_climb == Some(true),
        scale: c.scale.unwrap_or(1.0),
        variant: c.variant.unwrap_or(0),
        mark_variant: c.mark_variant.unwrap_or(0),
        skin_id: c.skin_id.unwrap_or(0),
        melee_cd: c.melee.as_ref().map(|m| m.cooldown).unwrap_or(20),
        retaliate,
        must_see: c.target.as_ref().map(|t| t.must_see).unwrap_or(false),
        look: c.look == Some(true),
        hitboxes: c.hitboxes.clone().unwrap_or_default(),
        sensors: c.sensors.clone().unwrap_or_default(),
        on_attack: c.melee.as_ref().and_then(|m| m.on_attack.clone()),
        timer: c.timer.clone(),
        despawn_now: c.instant_despawn == Some(true),
        breed: x.breedable.as_ref().map(|b| super::defs::Breed { items: b.items.clone(), with: b.with.iter().map(|w| w.0.clone()).collect(), tame: b.require_tame }),
        baby: x.ageable.as_ref().map(|a| super::defs::BabyDef { size: None, scale: x.scale_by_age.map(|s| s.0).unwrap_or(0.5), duration: a.duration as i32, feed: a.feed.clone() }),
        tempt: None,
        ride,
        tame: x.tameable.as_ref().map(|t| (t.items.clone(), t.chance)),
        professions: vec![],
        // rail_movement: トロッコと同じにレールを走る（cart.rs）
        vehicle: (x.rail == Some(true)).then_some(super::defs::VehicleKind::Minecart),
        special: super::newmob::Special::None,
        signs: Default::default(),
        swim: None,
        families,
        bpx: Some(Box::new(bx)),
        pushable: c.pushable.unwrap_or(false) || c.pushable_by_entity == Some(true),
        push_slack: e.push_slack,
    }
}

/// AI の型（独自モブは custom_ai.rs の振る舞いで動くので、hostile などの印にだけ使う）
fn brain_of(c: &Comps) -> Brain {
    let players = c.target.as_ref().is_some_and(|t| t.players);
    if c.explode.is_some() && players {
        Brain::Exploder
    } else if c.ranged.is_some() && players {
        Brain::Ranged
    } else if (players || c.hurt_by == Some(true)) && (c.melee.is_some() || c.attack.is_some()) {
        Brain::Melee
    } else if c.panic.is_some() || c.stroll.is_some() {
        Brain::Animal
    } else {
        Brain::Still
    }
}

/// その組み合わせの表（作ったものは使い回す）
pub fn def_for(idx: u32, groups: &[u16]) -> &'static MobDef {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<(u32, Vec<u16>), &'static MobDef>>> = std::sync::OnceLock::new();
    let t = super::tables();
    if groups.is_empty() {
        if let Some(e) = entity(idx) {
            if let Some(&i) = t.by_id.get(&e.id) {
                return &t.defs[i];
            }
        }
    }
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
    let key = (idx, groups.to_vec());
    if let Some(d) = c.get(&key) {
        return d;
    }
    let d: &'static MobDef = Box::leak(Box::new(build(entity(idx).expect("独自モブ"), idx, groups)));
    c.insert(key, d);
    d
}

/// 種類ごとのアニメーションの並び（初めて使うときに作る）
pub fn plan_of(idx: u32) -> Option<&'static crate::game::bp::anim::Plan> {
    static PLANS: std::sync::OnceLock<Vec<Option<crate::game::bp::anim::Plan>>> = std::sync::OnceLock::new();
    PLANS.get_or_init(|| crate::game::addon::get().map(|a| a.entities.iter().map(|e| crate::game::bp::anim::Plan::of(&e.anims)).collect()).unwrap_or_default()).get(idx as usize)?.as_ref()
}

// ---- 出来事 ----

/// property の新しい値（範囲に入れる）
fn set_prop(e: &EntityDef, m: &mut Mob, i: u16, new: PVal) {
    let Some(p) = e.props.get(i as usize) else { return };
    let new = match (new, &p.kind) {
        (PVal::I(x), PKind::Int { min, max, .. }) => PVal::I(x.clamp(*min, (*max).max(*min))),
        (PVal::F(x), PKind::Int { min, max, .. }) => PVal::I((x as i32).clamp(*min, (*max).max(*min))),
        (PVal::F(x), PKind::Float { min, max, .. }) => PVal::F(x.clamp(*min, max.max(*min))),
        (PVal::I(x), PKind::Float { min, max, .. }) => PVal::F((x as f32).clamp(*min, max.max(*min))),
        (PVal::F(x), PKind::Bool(_)) => PVal::I((x != 0.0) as i32),
        (PVal::I(x), PKind::Bool(_)) => PVal::I((x != 0) as i32),
        (PVal::F(x), PKind::Enum(..)) => PVal::I(x as i32),
        (x, _) => x,
    };
    if let Some(slot) = m.props.get_mut(i as usize) {
        if *slot != new {
            *slot = new;
            if p.sync {
                m.meta_dirty = true;
            }
        }
    }
}

fn st_take(m: &mut Mob) -> Box<St> {
    m.bpx.take().unwrap_or_default()
}

fn test_filter(f: &F, m: &Mob, st: &mut St, w: &mut Wd, rng: &mut Rng) -> bool {
    if f.is_true() {
        return true;
    }
    let mut env = MEnv::new(m, st, w, rng);
    f.eval(&mut env)
}

fn run(e: &EntityDef, ev: &Ev, m: &mut Mob, rng: &mut Rng, w: &mut Wd, depth: u32) -> bool {
    if depth > 16 {
        return false;
    }
    let mut st = st_take(m);
    if let Some(f) = &ev.filter {
        if !test_filter(f, m, &mut st, w, rng) {
            m.bpx = Some(st);
            return false;
        }
    }
    for g in &ev.remove {
        m.groups.retain(|x| x != g);
    }
    for g in &ev.add {
        if !m.groups.contains(g) {
            m.groups.push(*g);
        }
    }
    for (i, v) in &ev.set {
        let new = match v {
            SetVal::Const(x) => *x,
            SetVal::Inc(max) => match m.props.get(*i as usize) {
                Some(PVal::I(c)) if c < max => PVal::I(c + 1),
                _ => PVal::I(0),
            },
            SetVal::Expr(x) => {
                let mut env = MEnv::new(m, &mut st, w, rng);
                match x.eval(&mut env) {
                    V::N(f) => match e.props.get(*i as usize).map(|p| &p.kind) {
                        Some(PKind::Float { .. }) => PVal::F(f),
                        _ => PVal::I(f.round() as i32),
                    },
                    V::S(s) => match e.props.get(*i as usize).map(|p| &p.kind) {
                        Some(PKind::Enum(vals, _)) => match vals.iter().position(|x| x == molang::sym_str(s)) {
                            Some(k) => PVal::I(k as i32),
                            None => continue,
                        },
                        _ => continue,
                    },
                }
            }
        };
        set_prop(e, m, *i, new);
    }
    if ev.reset_target {
        m.ai.target = None;
        st.prey = None;
    }
    if ev.set_home {
        st.home = Some(m.pos);
    }
    if let Some((h, v)) = ev.stop_movement {
        if h {
            m.vel[0] = 0.0;
            m.vel[2] = 0.0;
            m.ai.goal = None;
            m.ai.path.clear();
        }
        if v {
            m.vel[1] = 0.0;
        }
    }
    if let Some(he) = &ev.home_event {
        super::custom_ai::home_event(m.rid, he);
    }
    if let Some(slot) = ev.drop_slot {
        let it = match slot {
            4 => m.equipment.take(),
            5 => m.decor.take(),
            k => m.gear.as_mut().and_then(|g| g.armor[k as usize].take()),
        };
        if let Some(it) = it {
            m.meta_dirty = true;
            if slot == 5 {
                m.ai.x.body_dirty = true;
            }
            super::custom_ai::drop_stack(m.rid, it);
        }
    }
    let me = Some(Id::M(m.rid));
    for (subj, cmds) in &ev.commands {
        let who = match subj {
            Subj::Me => me,
            Subj::Target => m.ai.target.map(Id::P).or(st.prey.map(Id::M)),
            Subj::Other | Subj::Player | Subj::Damager => w.other.as_ref().or(w.damager.as_ref()).map(|s| s.id),
            Subj::Parent => m.parent.map(Id::M),
            _ => me,
        };
        for c in cmds {
            queue_cmd(who, c);
        }
    }
    if let Some(v) = &ev.vibration {
        // ゲームの出来事の種類（移動・ブロックの音など）は 1 つにまとめる（スカルクセンサーが受ける）
        let _ = v;
        // vibration_damper は出さない
        if m.def().bpx.as_deref().is_none_or(|x| x.flags & crate::game::bp::entity::flag::DAMPER == 0) {
            super::sculk::vibrate(m.dim, m.pos, None, super::sculk::VKind::Step);
        }
    }
    m.bpx = Some(st);
    for s in &ev.sequence {
        run(e, s, m, rng, w, depth + 1);
    }
    for s in &ev.first_valid {
        if run(e, s, m, rng, w, depth + 1) {
            break;
        }
    }
    if !ev.randomize.is_empty() {
        let total: f32 = ev.randomize.iter().map(|r| r.0).sum();
        let mut x = rng.f32() * total;
        for (wt, r) in &ev.randomize {
            if x < *wt {
                run(e, r, m, rng, w, depth + 1);
                break;
            }
            x -= wt;
        }
    }
    if let Some((t, subj)) = &ev.trigger {
        match subj {
            Subj::Me => {
                if let Some(te) = e.events.get(t) {
                    run(e, te, m, rng, w, depth + 1);
                }
            }
            s => defer_to(m, *s, t, w),
        }
    }
    true
}

/// 自分以外への出来事を溜める
fn defer_to(m: &Mob, s: Subj, ev: &str, w: &Wd) {
    let st = m.bpx.as_deref();
    let to = match s {
        Subj::Target => m.ai.target.map(Id::P).or(st.and_then(|x| x.prey.map(Id::M))),
        Subj::Other | Subj::Player => w.other.as_ref().map(|x| x.id),
        Subj::Damager => w.damager.as_ref().or(w.other.as_ref()).map(|x| x.id),
        Subj::Parent => m.parent.map(Id::M),
        _ => None,
    };
    if let Some(Id::M(r)) = to {
        DEFER.with(|d| {
            let mut d = d.borrow_mut();
            if d.len() < 4096 {
                d.push((Id::M(r), ev.to_string(), Some(Id::M(m.rid))));
            }
        });
    }
}

/// 出来事を起こす（無ければ何もしない）。表が変わったら付け直す。世界は見ない（filters の世界の test は false）
pub fn fire(m: &mut Mob, name: &str, rng: &mut Rng) {
    fire_w(m, name, rng, &mut Wd::none());
}

/// 世界を見ながら出来事を起こす
pub fn fire_w(m: &mut Mob, name: &str, rng: &mut Rng, w: &mut Wd) {
    let Some(idx) = m.def().custom else { return };
    let Some(e) = entity(idx) else { return };
    let Some(ev) = e.events.get(name) else { return };
    let before = m.groups.clone();
    run(e, ev, m, rng, w, 0);
    if crate::script::events::wants(crate::script::events::k::DD_TRIGGER) {
        let gname = |g: &u16| e.groups.get(*g as usize).map(|x| x.0.clone());
        let added: Vec<String> = m.groups.iter().filter(|g| !before.contains(g)).filter_map(gname).collect();
        let removed: Vec<String> = before.iter().filter(|g| !m.groups.contains(g)).filter_map(gname).collect();
        crate::script::events::dd_trigger(m, name, &added, &removed);
    }
    if m.groups != before {
        m.groups.sort_unstable();
        refresh(m, rng);
    }
}

/// 出来事の口（Trig）を起こす: filters を見て、自分か相手に
pub fn fire_trig(m: &mut Mob, t: &Trig, rng: &mut Rng, w: &mut Wd) -> bool {
    let mut st = st_take(m);
    let ok = test_filter(&t.filters, m, &mut st, w, rng);
    m.bpx = Some(st);
    if !ok {
        return false;
    }
    let Some(ev) = &t.event else { return true };
    match t.target {
        Subj::Me => fire_w(m, ev, rng, w),
        s => defer_to(m, s, ev, w),
    }
    true
}

/// on_* の出来事
pub fn fire_on(m: &mut Mob, k: On, rng: &mut Rng, w: &mut Wd) {
    let Some(t) = m.def().bpx.as_ref().and_then(|x| x.on(k)).cloned() else { return };
    fire_trig(m, &t, rng, w);
}

/// groups が変わったあとに表を付け直す（体力は新しい上限まで・timer は変わったら掛け直す・印を付け直す）
pub fn refresh(m: &mut Mob, rng: &mut Rng) {
    let Some(idx) = m.def().custom else { return };
    let old_timer = m.def().timer.clone();
    let old_spawn = m.def().bpx.as_ref().and_then(|x| x.spawn.clone());
    let old_tr = m.def().bpx.as_ref().and_then(|x| x.transform.clone());
    let old_rs = m.def().bpx.as_ref().is_some_and(|x| x.flags & flag::RESUPPLY != 0);
    m.stats = def_for(idx, &m.groups);
    let d = m.stats;
    m.health = m.health.min(d.health);
    m.variant = d.variant;
    if let Some(c) = d.color {
        m.color = c;
    }
    if d.timer != old_timer || m.timer_at.is_none() {
        m.timer_at = d.timer.as_ref().map(|t| m.age + rng.range(t.ticks.0 as i32, t.ticks.1.max(t.ticks.0) as i32).max(0) as u64);
    }
    let x = d.bpx.as_deref();
    let flags = x.map(|x| x.flags).unwrap_or(0);
    // 部品で決まる状態（is_baby・is_tamed など）
    let baby = flags & flag::BABY != 0;
    if baby && m.baby_ticks == 0 {
        m.baby_ticks = i32::MAX / 2;
    } else if !baby && m.baby_ticks > 0 {
        m.baby_ticks = 0;
    }
    // trade_resupply が付いた: 取引を補充（村人の補充と同じ trade.rs の restock）
    if flags & flag::RESUPPLY != 0 && !old_rs {
        if let Some(t) = m.trade.as_mut() {
            t.restock();
        }
    }
    m.tamed = flags & flag::TAMED != 0;
    m.saddled = flags & flag::SADDLED != 0;
    m.sheared = flags & flag::SHEARED != 0;
    m.chested = flags & flag::CHESTED != 0;
    if flags & flag::PERSISTENT != 0 {
        m.persistent = true;
    }
    // アドオンの独自モブは minecraft:despawn が無ければ遠くても消えない（BDS 1.26.66。12/8 ロビーの銀河鉄道の車両が
    // 入口から 140 ブロック先で 128 より遠いとして消えていた）。バニラの名前のモブは karo の表どおり
    if x.is_some_and(|x| x.despawn.is_none()) && !m.def().id.starts_with("minecraft:") {
        m.persistent = true;
    }
    let mut lo: i64 = 0;
    if flags & flag::CHARGED != 0 {
        lo |= 1 << 9;
    }
    if flags & flag::IGNITED != 0 {
        lo |= 1 << 10;
    }
    if flags & flag::SHAKING != 0 {
        lo |= 1 << 40;
    }
    if flags & flag::STACKABLE != 0 {
        lo |= 1 << 37;
    }
    if flags & flag::STUNNED != 0 {
        lo |= 1 << 16;
    }
    if x.is_some_and(|x| x.input_ground == Some(true)) {
        lo |= 1 << 44;
    }
    let mut st = st_take(m);
    if st.sitting {
        lo |= 1 << 24;
    }
    m.ai.x.lo = lo;
    // spawn_entity・transformation の時刻（部品が変わったら掛け直す）
    let spawn = x.and_then(|x| x.spawn.clone());
    if spawn != old_spawn || st.spawn_at.len() != spawn.as_ref().map(|s| s.len()).unwrap_or(0) {
        st.spawn_at = spawn.iter().flatten().map(|s| m.age + (s.wait.0 + rng.f32() * (s.wait.1 - s.wait.0).max(0.0)).max(0.0) as u64 * 20).collect();
    }
    let tr = x.and_then(|x| x.transform.clone());
    if tr != old_tr || (tr.is_some() && st.transform_at.is_none()) {
        st.transform_at = tr.as_ref().map(|t| m.age + (t.delay * 20.0) as u64);
    }
    if let Some(a) = x.and_then(|x| x.ageable.as_ref()) {
        if st.grow_left <= 0 && baby {
            st.grow_left = (a.duration * 20.0) as i32;
        }
    }
    if let Some(b) = x.and_then(|x| x.breath.as_ref()) {
        if st.air == 0 {
            st.air = (b.total * 20.0) as i32;
        }
    }
    let goals = x.map(|x| x.goals.len()).unwrap_or(0);
    st.goal_t.resize(goals, 0);
    st.goal_t2.resize(goals, 0);
    st.cur = st.cur.filter(|c| (*c as usize) < goals);
    if x.and_then(|x| x.angry.as_ref()).is_some() && st.angry_until <= m.age {
        st.angry_until = m.age + (x.unwrap().angry.as_ref().unwrap().duration * 20.0) as u64;
    }
    if x.is_some_and(|x| x.explode_lit == Some(true)) && st.fuse <= 0 {
        st.fuse = (d.explode.map(|e| e.1).unwrap_or(1.5) * 20.0).max(1.0) as i32;
    } else if !x.is_some_and(|x| x.explode_lit == Some(true)) {
        st.fuse = 0;
    }
    m.bpx = Some(st);
    m.meta_dirty = true;
}

/// 毎 tick（動かす範囲のモブだけ。世界を見ないもの）: timer。消えるなら true。
/// 溜まった出来事（pending）は custom_ai::think が世界を見ながら起こす
pub fn tick(m: &mut Mob, rng: &mut Rng) -> bool {
    if let (Some(at), Some(t)) = (m.timer_at, m.def().timer.as_ref()) {
        if m.age >= at {
            m.timer_at = if t.looping { Some(m.age + rng.range(t.ticks.0 as i32, t.ticks.1.max(t.ticks.0) as i32).max(1) as u64) } else { Some(u64::MAX) };
            if let Some(ev) = &t.event {
                m.pending.push(ev.clone());
            }
        }
    }
    m.def().despawn_now
}

/// 溜まった出来事を起こす（custom_ai::think から。世界つき）
pub fn run_pending(m: &mut Mob, rng: &mut Rng, w: &mut Wd) {
    if m.pending.is_empty() {
        return;
    }
    for e in std::mem::take(&mut m.pending) {
        fire_w(m, &e, rng, w);
    }
}

/// damage_sensor が、その原因のダメージを条件なしで止めるか（出来事・filters のあるものは見ない。出来事は起こさない）。
/// 釣り竿で巻くとき（fishing.rs）に使う: BDS 1.26.70.3 では、`{"on_damage": {}, "deals_damage": false}` を持つ独自モブは
/// 浮きが付いても巻いて引かれない（12/21 #1576 のゲートで測った）
pub fn sensor_blocks(d: &super::defs::MobDef, cause: &str) -> bool {
    for s in &d.sensors {
        if s.cause.as_deref().is_some_and(|c| c != cause && cause_alias(c) != cause) {
            continue;
        }
        if !s.filters.is_true() || s.event.is_some() || s.script {
            continue;
        }
        if let Some((eq, what)) = &s.only {
            if (what == cause) != *eq {
                continue;
            }
        }
        if !s.deals {
            return true;
        }
    }
    false
}

/// damage_sensor: (かける倍率, 止めるか)。出来事は溜めておき、次の tick に起こす。
/// other・damager は殴った相手（人なら Snap::of_player、モブなら写し）
pub fn sense(m: &mut Mob, hit: &super::Hit) -> (f32, bool) {
    sense_with(m, hit, crate::script::active())
}

/// script_on: スクリプトが動いているか（試験で動いている場合を試すため分けた）
fn sense_with(m: &mut Mob, hit: &super::Hit, script_on: bool) -> (f32, bool) {
    let d = m.def();
    let cause = hit.cause;
    let damager: Option<Snap> = hit.player.map(|(p, _)| Snap { id: Id::P(p), pos: hit.from.unwrap_or(m.pos), ..player_stub() });
    let mut st = st_take(m);
    st.last_cause = cause_static(cause);
    let mut mult = 1.0;
    let mut blocked = false;
    // 自分への出来事は、傷の前にすぐ起こす（BDS と同じ。倒れる傷でも起きる）
    let mut now: Vec<String> = vec![];
    let mut w = Wd { sh: crate::script::shared(), other: damager.clone(), damager, cause: Some(cause_static(cause)), ..Wd::none() };
    let mut rng = Rng::new();
    for s in &d.sensors {
        if s.cause.as_deref().is_some_and(|c| c != cause && cause_alias(c) != cause) {
            continue;
        }
        if !s.filters.is_true() {
            let mut env = MEnv::new(m, &mut st, &mut w, &mut rng);
            if !s.filters.eval(&mut env) {
                continue;
            }
        } else if let Some((eq, what)) = &s.only {
            if (what == cause) != *eq && !s.script {
                continue;
            }
        }
        if let Some(e) = &s.event {
            if s.target == Subj::Me {
                now.push(e.clone());
            } else if let Some(Id::M(r)) = w.other.as_ref().map(|x| x.id) {
                DEFER.with(|q| q.borrow_mut().push((Id::M(r), e.clone(), Some(Id::M(m.rid)))));
            }
        }
        if s.script && !s.deals && !script_on {
            // スクリプトで体力を扱う前提のもの（on_damage に出来事か filters）: スクリプトが動いていないのでダメージは通す
            continue;
        }
        if !s.deals {
            blocked = true;
            break;
        }
        mult *= s.multiplier;
    }
    m.bpx = Some(st);
    for e in now {
        fire_w(m, &e, &mut rng, &mut w);
    }
    (mult, blocked)
}

fn player_stub() -> Snap {
    Snap {
        id: Id::P(Default::default()),
        pos: [0.0; 3],
        dim: 0,
        height: 1.8,
        def: None,
        health: 20.0,
        max: 20.0,
        baby: false,
        tamed: false,
        owner: None,
        variant: 0,
        mark: 0,
        skin: 0,
        color: 0,
        on_ground: true,
        on_fire: false,
        riding: false,
        riders: 0,
        named: true,
        persistent: true,
        moving: false,
        sitting: false,
        leashed: false,
        targetable: true,
        held: String::new(),
        effects: vec![],
        target: None,
        uid: 0,
        yaw: 0.0,
    }
}

/// 傷の原因の名前（static にそろえる）
fn cause_static(c: &str) -> &'static str {
    const ALL: [&str; 24] = [
        "entity_attack", "projectile", "fall", "fire", "fire_tick", "lava", "drowning", "suffocation", "magic", "wither", "entity_explosion", "block_explosion", "void", "contact",
        "freezing", "lightning", "override", "starve", "thorns", "anvil", "fly_into_wall", "sonic_boom", "campfire", "none",
    ];
    ALL.iter().find(|x| **x == c).copied().unwrap_or("none")
}

/// 傷を受けた（mod.rs の hurt から）: 誰から・いつ・原因
pub fn hurt_note(m: &mut Mob, hit: &super::Hit) {
    let age = m.age;
    let st = m.bpx.get_or_insert_with(Default::default);
    st.hurt_at = age;
    st.last_cause = cause_static(hit.cause);
    if let Some((p, _)) = hit.player {
        st.hurt_by = Some((Id::P(p), age));
    }
}

/// AddActor・SetActorData の entity properties（client_sync のものだけ。番号は名前の順の位置）
pub fn write_props(m: &Mob, w: &mut Writer) {
    let Some(e) = m.def().custom.and_then(entity) else {
        // バニラの property（アルマジロの armadillo_state・ミツバチの has_nectar。newmob.rs）
        let ps = super::newmob::props(m);
        w.varu32(ps.len() as u32);
        for (i, v) in ps {
            w.varu32(i).vari32(v);
        }
        w.varu32(0);
        return;
    };
    let mut ints = vec![];
    let mut floats = vec![];
    for (p, v) in e.props.iter().zip(&m.props) {
        if !p.sync {
            continue;
        }
        match v {
            PVal::I(x) => ints.push((p.net_index, *x)),
            PVal::F(x) => floats.push((p.net_index, *x)),
        }
    }
    w.varu32(ints.len() as u32);
    for (i, v) in ints {
        w.varu32(i).vari32(v);
    }
    w.varu32(floats.len() as u32);
    for (i, v) in floats {
        w.varu32(i).f32(v);
    }
}

/// 保存: definitions（+名前・+足した component_groups）と properties（BDS と同じ形。int は Int・bool は Byte・float は Float・enum は値の名前）
pub fn save(m: &Mob, c: &mut Compound) {
    let Some(e) = m.def().custom.and_then(entity) else { return };
    let mut defs = vec![Value::String(format!("+{}", e.id))];
    for &g in &m.groups {
        if let Some((n, _)) = e.groups.get(g as usize) {
            defs.push(Value::String(format!("+{n}")));
        }
    }
    c.insert("definitions", Value::List(8, defs));
    if !e.props.is_empty() {
        let mut p = Compound::new();
        for (d, v) in e.props.iter().zip(&m.props) {
            let val = match (&d.kind, v) {
                (PKind::Bool(_), PVal::I(x)) => Value::Byte(*x as i8),
                (PKind::Enum(vals, _), PVal::I(x)) => Value::String(vals.get(*x as usize).cloned().unwrap_or_default()),
                (_, PVal::I(x)) => Value::Int(*x),
                (_, PVal::F(x)) => Value::Float(*x),
            };
            p.insert(d.name.clone(), val);
        }
        c.insert("properties", Value::Compound(p));
    }
    // 座っている・怒り（BDS の Sitting・IsAngry）
    if let Some(st) = m.bpx.as_deref() {
        if st.sitting {
            c.insert("Sitting", Value::Byte(1));
        }
        if !st.trusted.is_empty() {
            c.insert("KaroTrusted", Value::List(4, st.trusted.iter().map(|t| Value::Long(*t)).collect()));
        }
        // genetics（KaroGenes: main・hidden を交互に）
        if !st.genes.is_empty() {
            c.insert("KaroGenes", Value::List(3, st.genes.iter().flat_map(|g| [Value::Int(g.0), Value::Int(g.1)]).collect()));
        }
    }
}

/// 読む: definitions と properties を戻す（entity_spawned は起こさない）
pub fn load(m: &mut Mob, c: &Compound, rng: &mut Rng) {
    let Some(e) = m.def().custom.and_then(entity) else { return };
    if let Some(Value::List(_, l)) = c.get("definitions") {
        let mut g: Vec<u16> = l.iter().filter_map(|v| if let Value::String(s) = v { s.strip_prefix('+') } else { None }).filter_map(|n| e.group_index(n)).collect();
        g.sort_unstable();
        g.dedup();
        m.groups = g;
    }
    if let Some(Value::Compound(p)) = c.get("properties") {
        for (i, d) in e.props.iter().enumerate() {
            let Some(v) = p.get(&d.name) else { continue };
            let val = match (&d.kind, v) {
                (PKind::Float { .. }, Value::Float(x)) => PVal::F(*x),
                (PKind::Enum(vals, _), Value::String(s)) => PVal::I(vals.iter().position(|x| x == s).unwrap_or(0) as i32),
                (_, Value::Byte(x)) => PVal::I(*x as i32),
                (_, Value::Int(x)) => PVal::I(*x),
                (_, Value::Short(x)) => PVal::I(*x as i32),
                _ => continue,
            };
            if let Some(slot) = m.props.get_mut(i) {
                *slot = val;
            }
        }
    }
    if matches!(c.get("Sitting"), Some(Value::Byte(1))) {
        m.bpx.get_or_insert_with(Default::default).sitting = true;
    }
    if let Some(Value::List(_, l)) = c.get("KaroTrusted") {
        m.bpx.get_or_insert_with(Default::default).trusted = l.iter().filter_map(|x| if let Value::Long(i) = x { Some(*i) } else { None }).collect();
    }
    if let Some(Value::List(_, l)) = c.get("KaroGenes") {
        let v: Vec<i32> = l.iter().filter_map(|x| if let Value::Int(i) = x { Some(*i) } else { None }).collect();
        let st = m.bpx.get_or_insert_with(Default::default);
        st.genes = v.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect();
        st.genes_done = true;
    }
    m.timer_at = None;
    refresh(m, rng);
}

/// experience_reward の on_death（Molang。無ければ表の値）
pub fn death_xp(m: &mut Mob, rng: &mut Rng) -> Option<i32> {
    let e = m.def().bpx.as_ref()?.xp_expr.as_ref()?.0.clone()?;
    let mut st = st_take(m);
    let mut w = Wd::none();
    let v = e.num(&mut MEnv::new(m, &mut st, &mut w, rng));
    m.bpx = Some(st);
    Some(v.max(0.0).round() as i32)
}

/// Expr を評価する（custom_ai から）
pub fn eval(m: &mut Mob, e: &Expr, rng: &mut Rng, w: &mut Wd) -> V {
    let mut st = st_take(m);
    let v = e.eval(&mut MEnv::new(m, &mut st, w, rng));
    m.bpx = Some(st);
    v
}

/// filters を評価する（custom_ai から）
pub fn check(m: &mut Mob, f: &F, rng: &mut Rng, w: &mut Wd) -> bool {
    if f.is_true() {
        return true;
    }
    let mut st = st_take(m);
    let r = test_filter(f, m, &mut st, w, rng);
    m.bpx = Some(st);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Earth のカジノの台・ディーラー（KaroEarthBehavior karoearth/entities/earth/slot.json の damage_sensor そのまま）。
    /// 「adminmode タグの無い相手からの傷は止める」「殴る以外の傷は止める」。人が殴っても体力が減らないこと（12/21 カジノの台が消えた）
    #[test]
    fn casino_sensor_blocks_player_hits() {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        let sh = Shared::new(None, cfg);
        let j: serde_json::Value = serde_json::from_str(
            r#"{"minecraft:entity":{"description":{"identifier":"mc:slot"},"components":{
              "minecraft:health":{"value":1000,"max":1000},"minecraft:physics":{"has_gravity":true},"minecraft:knockback_resistance":{"value":1},
              "minecraft:damage_sensor":{"triggers":[
                {"on_damage":{"filters":{"all_of":[{"test":"has_tag","subject":"other","operator":"!=","value":"adminmode"}]}},"deals_damage":false},
                {"on_damage":{"filters":{"all_of":[{"test":"has_damage","subject":"self","operator":"!=","value":"attack"}]}},"deals_damage":false}]}}}}"#,
        )
        .unwrap();
        let def: &'static MobDef = Box::leak(Box::new(build(&crate::game::addon_entities::parse_entity(&j).unwrap(), 0, &[])));
        let base = super::super::tables().find("minecraft:pig").unwrap();
        let mut mobs = super::super::Mobs::default();
        let rid = mobs.spawn(&sh, base, [0.5, 64.0, 0.5], 0.0, true);
        let m = mobs.list.get_mut(&rid).unwrap();
        m.stats = def;
        m.health = 1000.0;
        // スクリプトが動いているとき（本番）: 人が殴っても・落ちても止める
        let hit = super::super::Hit { player: Some((Default::default(), 0)), fire: false, from: Some([0.5, 64.0, -1.0]), kb: 0.0, cause: "entity_attack" };
        assert!(sense_with(m, &hit, true).1, "人が殴った傷を止めなかった");
        let fall = super::super::Hit { player: None, fire: false, from: None, kb: 0.0, cause: "fall" };
        assert!(sense_with(m, &fall, true).1, "落下の傷を止めなかった");
        // adminmode の人は通す（BDS の条件）。KDS はここで人のタグを見られないので止める側に倒れる（運営は /kill で消す）
    }

    #[test]
    fn brain_mapping() {
        let j: serde_json::Value = serde_json::from_str(
            r#"{"minecraft:entity":{"description":{"identifier":"t:m"},
              "component_groups":{"act":{"minecraft:attack":{"damage":7},
                 "minecraft:behavior.nearest_attackable_target":{"entity_types":[{"filters":{"test":"is_family","subject":"other","value":"player"},"max_dist":40}],"must_see":true},
                 "minecraft:behavior.melee_box_attack":{"speed_multiplier":1.25,"cooldown_time":0.5}}},
              "components":{"minecraft:health":{"value":30,"max":30},"minecraft:movement":{"value":0.25},"minecraft:behavior.random_stroll":{"speed_multiplier":0.9},
                 "minecraft:collision_box":{"width":1.2,"height":2.5},"minecraft:type_family":{"family":["monster"]}}}}"#,
        )
        .unwrap();
        let e = crate::game::addon_entities::parse_entity(&j).unwrap();
        let b = build(&e, 0, &[]);
        assert_eq!(b.brain, Brain::Animal);
        assert_eq!(b.category, "monster");
        let a = build(&e, 0, &[0]);
        assert_eq!(a.brain, Brain::Melee);
        assert!(a.hostile && a.must_see);
        assert_eq!((a.attack, a.melee_cd, a.follow, a.health, a.width), (7.0, 10, 40.0, 30.0, 1.2));
        // 振る舞いは優先の順
        let x = a.bpx.as_ref().unwrap();
        assert!(x.goals.windows(2).all(|w| w[0].prio <= w[1].prio));
        assert_eq!(x.goals.len(), 3);
    }

    /// #1576: ゲート（KaroEarthBehavior の mc:gate_c の部品）は、damage_sensor で飛び道具を止め、吹き飛びにくさ 1。
    /// 釣り竿で引かれない（fishing.rs の can_pull）。filters・出来事つきのセンサーや、ほかの原因だけのセンサーは止めない扱い
    #[test]
    fn rod_blocked_by_gate_parts() {
        let parse = |c: &str| {
            let j: serde_json::Value = serde_json::from_str(&format!(r#"{{"minecraft:entity":{{"description":{{"identifier":"t:g"}},"components":{{{c}}}}}}}"#)).unwrap();
            build(&crate::game::addon_entities::parse_entity(&j).unwrap(), 0, &[])
        };
        let gate = parse(
            r#""minecraft:collision_box":{"width":2,"height":2},"minecraft:health":{"value":8000,"max":8000},
               "minecraft:damage_sensor":{"triggers":[{"on_damage":{},"deals_damage":false}]},"minecraft:knockback_resistance":10000,"minecraft:physics":{}"#,
        );
        assert!(sensor_blocks(&gate, "projectile"));
        assert!(gate.kb_resist >= 1.0);
        let plain = parse(r#""minecraft:collision_box":{"width":0.9,"height":0.9},"minecraft:physics":{},"minecraft:movement":{"value":0.25}"#);
        assert!(!sensor_blocks(&plain, "projectile"));
        assert!(plain.kb_resist < 1.0);
        let fall_only = parse(r#""minecraft:damage_sensor":{"triggers":[{"cause":"fall","deals_damage":false}]}"#);
        assert!(!sensor_blocks(&fall_only, "projectile"));
        let proj = parse(r#""minecraft:damage_sensor":{"triggers":{"cause":"projectile","deals_damage":false}}"#);
        assert!(sensor_blocks(&proj, "projectile"));
        let filtered = parse(r#""minecraft:damage_sensor":{"triggers":[{"on_damage":{"filters":{"test":"is_family","subject":"other","value":"player"}},"deals_damage":false}]}"#);
        assert!(!sensor_blocks(&filtered, "projectile"));
    }
}

/// PlayerUpdateEntityOverrides（325。BDS 1.26.66: 実体の unique id・net_index・種類 0 全部外す/1 外す/2 整数/3 小数・種類の名前・値）
fn override_packet(rid: u64, net_index: u32, v: Option<Option<PVal>>) -> Vec<u8> {
    crate::proto::packets::packet(325, |w| {
        w.vari64(rid as i64).varu32(net_index);
        match v {
            None => {
                w.varu32(0).string("clearoverrides");
            }
            Some(None) => {
                w.varu32(1).string("removeoverride");
            }
            Some(Some(PVal::I(x))) => {
                w.varu32(2).string("setintoverride").i32(x);
            }
            Some(Some(PVal::F(x))) => {
                w.varu32(3).string("setfloatoverride").f32(x);
            }
        }
    })
}

/// 見る人ごとの上書きを置く（Some）・外す（None）。覚えて、その人が見ていれば送る
pub fn override_set(m: &mut Mob, to: ConnId, net_index: u32, v: Option<PVal>, out: &mut Outbox) {
    let map = m.prop_over.get_or_insert_with(Default::default);
    let list = map.entry(to).or_default();
    list.retain(|x| x.0 != net_index);
    if let Some(x) = v {
        list.push((net_index, x));
    }
    if list.is_empty() {
        map.remove(&to);
    }
    if map.is_empty() {
        m.prop_over = None;
    }
    if m.viewers.contains(&to) {
        out.push(to, override_packet(m.rid, net_index, Some(v)));
    }
}

/// その人の上書きを全部外す（BDS は上書きが無くても送る）
pub fn override_clear(m: &mut Mob, to: ConnId, out: &mut Outbox) {
    if let Some(map) = m.prop_over.as_mut() {
        map.remove(&to);
        if map.is_empty() {
            m.prop_over = None;
        }
    }
    if m.viewers.contains(&to) {
        out.push(to, override_packet(m.rid, 0, None));
    }
}

/// 見え始めた人へ、その人の上書きを送り直す（AddActor のあと）
pub fn resend_overrides(m: &Mob, to: ConnId, out: &mut Outbox) {
    if let Some(list) = m.prop_over.as_ref().and_then(|x| x.get(&to)) {
        for &(i, v) in list {
            out.push(to, override_packet(m.rid, i, Some(Some(v))));
        }
    }
}
