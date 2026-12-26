//! モブ（生き物のエンティティ）。表は BDS の behavior_packs から（defs.rs・tools/mobs-from-bp.py）。
//!
//! 軽さの決まり:
//! - 動かすのはプレイヤーから tick-distance（server.properties、既定 4 チャンク）以内のモブだけ。遠いモブは止める。
//! - それより遠くなったチャンクのモブは、チャンクの記録（0x32 = BDS の古い形の Entity 記録。LevelDB へ戻すと BDS が読む）へ書いて手放す。
//!   自然に湧いた敵・動物（名前もコマンドも無いもの）は書かずに消す（遠くで消える despawn と同じ扱い）。
//! - 見せるのは近くのプレイヤーにだけ（AddActor/RemoveActor）、動きは動いたときだけ、2 tick に 1 回まで。
//! - 道探し（A*）は 1 tick に数回・1 回あたり 160 ノードまで。
//! - ブロックは 1 tick の間だけ覚える（physics::Terrain）。

pub mod thrown;
mod aim;
mod allay;
mod camel;
pub mod fishing;
pub mod arrows;
pub mod cloud;
pub mod firework;
pub mod falling;
pub mod tnt;
pub mod lightning;
pub mod ai;
pub mod defs;
pub mod avoid;
pub mod look;
pub mod crops;
pub mod barter;
pub mod piglin;
pub mod hull;
pub mod bucket;
pub mod memo;
pub mod life;
pub mod env;
pub mod path;
pub mod physics;
pub mod ride;
pub mod spawn;
pub mod custom;
pub mod custom_ai;
pub mod trade;
pub mod effect_fx;
pub mod dragon;
pub mod crystal;
pub mod nether_spawn;
pub mod outpost_spawn;
pub mod hut_spawn;
pub mod light;
pub mod armor_stand;
pub mod villager;
pub mod cart;
mod hopcart;
pub mod raid;
pub mod newmob;
pub mod hive;
pub mod sculk;
pub mod spots;
pub mod campfire;
pub mod heart;
pub mod bell;
pub mod trial;
pub mod spawner;
pub mod vault_show;
pub mod vlife;
pub mod slime;
pub mod swim;
pub mod turtle;
pub mod dolphin;
pub mod golem;
pub mod llama;
pub mod npc;
pub mod phantom;
pub mod vex;
pub mod ghast;
pub mod blaze;
pub mod evoker;
pub mod witch;
pub mod horse_trap;
mod strider;
pub mod vdoor;
pub mod bp_gear;
pub mod build;
pub mod door_break;
pub mod raider;
pub mod ravager;
pub mod goat;
pub mod axolotl;
pub mod mobfight;
pub mod zhunt;
pub mod jockey;
pub mod hanging;
pub mod eye;
pub mod wither;
pub mod guardian;
pub mod gear;
pub mod tame;
pub mod farm;
pub mod fly;
pub mod critters;
pub mod more;
pub mod more2;
pub mod ambient;
pub mod push;
/// 12/13 まで読むだけだった部品の metadata・体の動き（bp/entity/parts.rs）
pub mod bp_parts;
pub mod shulker;

use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::io::Writer;
use crate::proto::nbt::{self, Compound, Enc, Value};
use crate::proto::packets::{self as pk, packet};
use defs::{Brain, MobDef, MobTables};
use physics::Terrain;
use std::collections::{HashMap, HashSet};
pub use arrows::{player_shoot, Arrow};
use arrows::arrow_add;

/// チャンクのエンティティの記録（Bedrock の古い形。LittleEndian NBT が並ぶ）。
pub const TAG_ENTITY: u8 = 0x32;
/// 落とし物の identifier（BDS の記録と同じ）
pub const ITEM_ID: &str = "minecraft:item";
type ItemMap = HashMap<u64, crate::game::entities::ItemEntity>;

pub fn tables() -> &'static MobTables {
    static T: std::sync::OnceLock<MobTables> = std::sync::OnceLock::new();
    T.get_or_init(MobTables::load)
}

/// AI の状態。
#[derive(Default, Clone)]
pub struct Ai {
    pub target: Option<ConnId>,
    /// 狙っている相手がモブのとき、その写し（mobfight.rs。target は mobfight::id_of）
    pub foe: Option<Box<[PlayerView; 1]>>,
    pub path: Vec<[i32; 3]>,
    /// path と同じ長さ: 角を切らない所（扉・危ない所のそば）。長さが違えば切ってよい
    pub path_nocut: Vec<bool>,
    /// path と同じ長さ: 足の高さ（点のマスの下の面から。ハーフの上は 0.5・土の道の上は −0.0625）。長さが違えば 0 と見る
    pub path_floor: Vec<f32>,
    /// ai::go_to が、まっすぐは行けないとして道で向かっている行き先。道を歩き終えたら、ここへ押し続けずに待つ（ai::steer）
    pub routed: Option<[f32; 3]>,
    /// 歩く速さの助走（ai::stride。止まると 0 から）と、それを進めた tick（age）
    pub pace: f32,
    pub pace_at: u64,
    /// 詰まりの見張り（Java の doStuckDetection: 100 tick ごとに動いた量を見る）
    pub stuck_at: u64,
    pub stuck_pos: [f32; 3],
    pub path_goal: Option<[i32; 3]>,
    pub path_at: u64,
    /// 歩き回り・逃げで決めた行き先（ai::stroll_to。steer で道を探し直す時も同じ見方をする）
    pub stroll_goal: Option<[f32; 3]>,
    /// 歩いて行く先と速さの倍率
    pub goal: Option<([f32; 3], f32)>,
    pub next_think: u64,
    pub panic_until: u64,
    pub attack_cd: u32,
    /// クロスボウの装填（ai.rs crossbow_tick）: 込めている tick 数（0 = 込めていない）・込め終わったか・持ち物を送り直すか
    pub xb: u8,
    pub xb_loaded: bool,
    pub xb_send: bool,
    /// クリーパーの導火線（-1 = 付いていない）
    pub fuse: i32,
    /// 火打石で火を付けられた（離れても止まらない。BDS の creeper の interact・Java の Creeper.ignite）
    pub lit: bool,
    pub angry_until: u64,
    pub tp_cd: u32,
    pub egg_in: i32,
    /// 殴られて飛ばされている間は歩かない
    pub stun: u32,
    pub look_at: Option<[f32; 3]>,
    /// 見回し（look_near）: いつまで見るか・見ている人
    pub look_until: u64,
    pub look_player: Option<ConnId>,
    /// 体の向きの見張り（Java の BodyRotationControl: 頭が落ち着いてからの tick と、そのときの頭の向き）
    pub stable_head: f32,
    pub stable_ticks: u32,
    pub jump_cd: u32,
    /// 恋の相手（life.rs が決める）
    pub mate: Option<u64>,
    /// 付いて行く親の位置（子供）
    pub follow: Option<[f32; 3]>,
    /// 食べ物で誘っている人
    pub tempted: Option<ConnId>,
    /// 決まった振る舞いのモブの状態（newmob.rs）
    pub x: newmob::X,
    pub goat: goat::Goat,
    pub axo: axolotl::State,
    /// 子供のゾンビの仲間のジョッキー（jockey.rs。find_mount）: 0 = ちがう、1〜 = 乗る相手を探す（失敗の数 + 1）
    pub jockey: u8,
    /// 乗りに行く相手（モブ・その場所・向かい始めた tick）。ai::think がそこへ歩く
    pub jockey_to: Option<(u64, [f32; 3], u64)>,
    /// 乗っている席（乗り物から見た 横・上・前後。ride.rs の mob_riders と、見た目の 56）
    pub jockey_seat: Option<[f32; 3]>,
    /// rideable の乗り物（ボート・トロッコ・馬など）に乗っているモブの席: 見た目の 56（席の位置 + 乗る者の高さ）・
    /// 57/58（向きの固定）・59/60（rotate_rider_by）。BDS 1.26.70.3 と同じ（ride.rs の mob_riders）
    pub ride_seat: Option<([f32; 3], Option<f32>, Option<f32>)>,
    /// 乗った順（ride.rs の mob_riders。0 = まだ数えていない）と、送ったつながりの型（1 = 1 人目・2 = ほか）
    pub ride_order: u64,
    pub ride_link: u8,
    /// ファントムの回る・急降下の状態（phantom.rs）
    pub phantom: Option<Box<phantom::Fly>>,
}

pub struct Mob {
    pub rid: u64,
    pub def: usize,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    /// 体の向き（進む向き。MoveActorDelta の ry）
    pub yaw: f32,
    pub pitch: f32,
    /// 頭の向き（見ている向き。体から ±75 度まで。MoveActorDelta の rh）
    pub head_yaw: f32,
    pub health: f32,
    pub on_ground: bool,
    /// 立っているブロックの滑り×0.91（ふつうの 0.546 なら 0。氷・行動パックの friction。体の動きと歩く力に使う）
    pub slip: f32,
    pub fire_ticks: i32,
    /// 息・埋まり・粉雪の数え（env.rs）
    pub env: env::Env,
    /// 個体の大きさの倍率（サケの 0.5・1・1.5。ほかは 1）
    pub size_k: f32,
    /// 村人の肌（0〜5。metadata 104。villager_v2.json の villager_skin_0〜5）
    pub skin: i32,
    pub age: u64,
    /// 名前・コマンド・保存から = 遠くでも消えない
    pub persistent: bool,
    /// 消えずに遠くにいる時間の数え始め（tick。0 = 次に見た時から。人から 32 マス以内にいるか、傷を受けると数え直す。fades）
    far_since: u64,
    /// 洞窟で湧いた（上限を地上と分けて数える）
    pub cave: bool,
    pub name: Option<String>,
    /// minecraft:npc の名前（112）・台詞（100）・ボタン（41）。npc.rs
    pub npc: Option<Box<npc::Npc>>,
    pub sheared: bool,
    pub color: i32,
    pub equipment: Option<Stack>,
    pub ai: Ai,
    /// 無敵の終わり（age）と、その間に受けた量
    pub immune_until: u64,
    last_damage: f32,
    /// 最後に殴ったプレイヤー（いつ・ドロップ増加のレベル）
    pub last_player_hit: Option<(ConnId, u64, i32)>,
    /// 最後に傷を与えたモブ（種類・飼われているか・いつ）と、人が跳ね返した火の玉（落とし物の killed_by_entity・damaged_by_entity）
    pub last_mob_hit: Option<(&'static str, bool, u64)>,
    pub last_fireball: u64,
    /// 雷で帯電したクリーパー（minecraft:is_charged。爆発の強さ 6）
    pub charged: bool,
    /// 帯電したクリーパーの爆発で倒れた: 頭を落とす（1 回の爆発で 1 つ）
    pub head_drop: bool,
    /// 乗っているモブの種類（倒れたときの passenger_of_entity。mobs::tick が入れる）
    pub mount_kind: &'static str,
    fall: f32,
    /// 死んだ（倒れる絵の間 20 tick 残す）
    pub dead: Option<u32>,
    pub(crate) viewers: HashSet<ConnId>,
    sent_pos: [f32; 3],
    sent_rot: [u8; 2],
    sent_head: u8,
    sent_ground: bool,
    /// 最後に動きを送った tick（MoveActorDelta の ticks）
    sent_at: u64,
    /// いちばん近い同じ次元の人までの水平距離の 2 乗（1 秒に 1 回測る。間引きに使う）
    near2: f32,
    pub(crate) meta_dirty: bool,
    sent_flags: i64,
    /// 最後に知らせた狙う相手（SetActorData 6。sync_aim）
    sent_aim: Option<ConnId>,
    /// ポーションの効果
    pub effects: crate::game::effects::Effects,
    /// 虫食いで出すシルバーフィッシュの数（effect_fx.rs が出す）
    pub infest: u8,
    /// 今の表（バニラは tables().defs[def]。独自モブは足した component_groups ごとの表。custom.rs）
    pub stats: &'static MobDef,
    /// 独自モブ: 足している component_groups（番号の順）・property の値・次の tick に起こす出来事・timer の時刻（age）
    pub groups: Vec<u16>,
    pub props: Vec<crate::game::addon_entities::PVal>,
    /// 見る人ごとのプロパティの上書き（Player.setPropertyOverrideForEntity。人 → [(net_index, 値)]。custom.rs の override_set）。無ければ None
    pub prop_over: Option<Box<HashMap<ConnId, Vec<(u32, crate::game::addon_entities::PVal)>>>>,
    pub pending: Vec<String>,
    pub timer_at: Option<u64>,
    /// 独自モブの動いている状態（振る舞い・センサー・変数。custom.rs の St）
    pub bpx: Option<Box<custom::St>>,
    /// 次元（src/game/dim.rs）
    pub dim: i32,
    /// 子供の残り tick（0 = 大人。life.rs）
    pub baby_ticks: i32,
    /// 恋の残り tick・次に繁殖できるまでの tick・餌をくれた人
    pub love: i32,
    pub breed_cd: i32,
    /// 相手が決まってからの tick（60 で子ができる。life.rs）
    pub mate_t: i32,
    pub love_cause: Option<ConnId>,
    /// 親（子供が付いて行く）
    pub parent: Option<u64>,
    pub saddled: bool,
    pub tamed: bool,
    /// 飼い主（プレイヤーの unique id）
    pub owner: Option<i64>,
    /// 野生の馬の気性（乗って懐く確率 %）と、次に暴れる時（age）
    pub temper: i32,
    pub buck_at: u64,
    /// 乗っている人（接続・runtime id。ride.rs）
    pub rider: Option<(ConnId, u64)>,
    /// 乗った人が最後に送ってきた位置（クライアントが動かしているかを見る）
    pub rider_seen: [f32; 3],
    /// クライアントが最後に動かした（age。10 tick の間はサーバーが動かさない）
    pub driven_at: u64,
    /// 釣り竿のブースト（バニラの豚・ストライダー: 終わりの age と速さの倍）
    pub item_boost: (u64, f32),
    /// トロッコ: レールの上・前へ押す力
    pub rail: bool,
    pub cart_push: [f32; 2],
    /// 種類違い（ボートの木・村人の職業）
    pub variant: i32,
    /// 村人の取引（初めて開いたときに作る）
    pub trade: Option<Box<trade::TradeState>>,
    /// リードを持っている人（接続・runtime id）
    pub leash: Option<(ConnId, u64)>,
    /// リードで引かれている乗り物の、前の tick の位置（動けずに止まっているかを見る。life.rs の pull_vehicle）
    pub leash_prev: [f32; 3],
    /// エンダードラゴン戦のドラゴン・水晶（動きは dragon.rs。ふつうの tick・手放し・保存から外す）
    pub boss: bool,
    /// エンドクリスタルの光線の先（BlockTarget 47）
    pub beam: Option<[i32; 3]>,
    /// 人が置いたエンドクリスタル（台を見せない。保存は ShowBottom = 0）
    pub no_base: bool,
    /// 乗っているモブ（ラヴェジャーに乗る襲撃者。ride.rs の mob_riders）と、乗っている絵（SetActorLink）を送った人
    pub mount: Option<u64>,
    /// 保存の UniqueID（読んだ記録のもの）と、まだ乗せていない乗り手の UniqueID・待った tick（ride::resolve_links が LinksTag の相手を探す）
    pub src_uid: i64,
    pub link_wait: Vec<(i64, u64)>,
    pub mount_sent: HashSet<ConnId>,
    /// 防具立て（着ている物・姿勢。手の物は equipment）
    pub stand: Option<Box<armor_stand::Stand>>,
    /// ほかのモブの防具・拾った印（gear.rs。無ければ None）
    pub gear: Option<Box<gear::Gear>>,
    /// 2 人目からの乗る人（乗った順。席は defs::RideDef::seat_for。ride.rs）
    pub passengers: Vec<(ConnId, u64)>,
    /// 乗っているモブの数（Mob.mount がこの乗り物。ride.rs の mob_riders が毎 tick 数える）。席は人のあとに並ぶ
    pub mob_riders: u8,
    /// 乗っている者の並び（人 → モブ）の印。変わったら全員のつながりを送り直す（ride.rs の mob_riders）
    pub link_roster: u64,
    /// 乗り物・馬の持ち物（チェスト付きボート 27・馬 2・ロバ/ラバ/ラマ 16。馬の 0 番は鞍。ride.rs）
    pub inv: Option<Vec<Option<Stack>>>,
    /// ロバ・ラバ・ラマにチェストを付けた
    pub chested: bool,
    /// 馬の跳ぶ力（0.4〜1.0。BDS の minecraft:horse.jump_strength）と、跳ぶのをためている tick
    pub jump_strength: f32,
    /// ラマの強さ（1〜5。チェストの枠が 3 ずつ増える）。ラマでなければ 0
    pub strength: u8,
    /// その個体の体力の最大（0 = 定義の値。馬の仲間は 15〜30 で個体ごと・小さい硫黄キューブは 4）
    pub max_health: f32,
    /// スクリプトが決めた移動の速さ（EntityMovementComponent.setCurrentValue。None は表の値 d.speed）
    pub move_speed: Option<f32>,
    pub jump_hold: u16,
    /// 村人の仕事場のブロック・治療の割引（BDS の LowTierCuredDiscount・HighTierCuredDiscount。0 か負。trade.rs の priced）。
    /// ゾンビ村人が治る時（age。0 = 治していない）。villager.rs
    pub job_site: Option<[i32; 3]>,
    pub cure: [i32; 2],
    pub convert_at: u64,
    /// ラマのじゅうたん（馬の鎧は inv の 1 番。ride.rs の body_item）
    pub decor: Option<Stack>,
    /// 読んだ記録のうち karo が扱わない欄（BDS の職業の definitions・PreferredProfession・馬の速さの Attributes・動的プロパティなど）。
    /// 保存のときに karo の欄の下へ戻す（bds_extra_of・merge_extra）。12/8: 前は捨てていたので、BDS→karo→BDS で村人の職業や馬の模様が変わった
    pub bds_extra: Option<Box<Compound>>,
    /// 体の防具の防御点（馬の鎧。ride::refresh_body）
    pub body_pts: f32,
    /// ホッパー付きトロッコ: アクティベーターレールで止められている（cart.rs）
    pub cart_lock: bool,
    /// アクティベーターレールの電気に反応するトロッコが、その上にいる（止まっていても毎 tick 見る。cart.rs）
    pub act_rail: bool,
    /// 次に入れ物から吸ってよい tick（hopcart.rs）
    pub hop_next: u64,
    /// 直前の tick に、ピストンか埋まりの押し出しで動いた（physics::depen の hop）
    pub nudged: bool,
    /// 村人の暮らし（家のベッド・眠る・食べ物・噂。vlife.rs）。村人だけ
    pub vl: Option<Box<vlife::VLife>>,
    /// 襲撃の番号（raid.rs。0 = 襲撃者でない）・隊長（頭に不吉な旗）
    pub raid_id: u32,
    pub captain: bool,
    /// エンダーマンが持っているブロック（ネットワークの番号）
    pub carried: Option<u32>,
    /// 木の扉を壊せる（door_break.rs。1 ゾンビの仲間・2 襲撃のヴィンディケーター）
    pub door_break: u8,
    /// 人が組み立てた（build.rs。アイアンゴーレムは人にやり返さない）
    pub player_made: bool,
    /// 村人の種類（MarkVariant。0 平原・1 砂漠・2 ジャングル・3 サバンナ・4 雪・5 沼・6 タイガ。湧いた所のバイオームで決める）
    pub mark: i32,
    /// 2 つめの色（熱帯魚の模様の色。metadata 82・保存は Color2）
    pub color2: i32,
    /// 絵画・首ひもの結び目（hanging.rs）
    pub hang: Option<Box<hanging::Hang>>,
    /// つないでいる結び目（runtime id）と、読み直した保存の LeasherID（結び目が出るのを待つ）
    pub knot: Option<u64>,
    pub knot_wait: Option<i64>,
    /// /kill で消えた（ボートは何も落とさない。BDS 1.26.70.3）
    pub cmd_killed: bool,
    /// クリエイティブのプレイヤーが壊した乗り物（何も落とさない）
    pub no_drop: bool,
    /// 倒れた体が消える時に出す経験値（on_death が決める）
    pub xp_due: i32,
    /// 倒れた次の tick に落とす物（on_death がくじを引き、drop_due が出す）
    pub loot_due: Vec<Stack>,
    /// 頭が水の中（鳴き声の名前を ambient.in.water へ。ambient.rs）
    pub head_wet: bool,
    /// 初めて見せる時に一緒に送る音（分かれたスライムの born。BDS 1.26.66 で見た）
    pub first_sounds: Vec<(&'static str, [f32; 3])>,
}

/// プレイヤーの、モブから見える所だけの写し（tick の初めに作る）。
#[derive(Clone)]
pub struct PlayerView {
    pub id: ConnId,
    pub rid: u64,
    pub feet: [f32; 3],
    pub eye: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// 狙ってよい（サバイバル・アドベンチャーで生きている）
    pub targetable: bool,
    pub view_blocks: f32,
    pub pumpkin: bool,
    /// 次元
    pub dim: i32,
    /// 手に持っている物の名前（誘う食べ物）
    pub held: String,
    /// 寝ているベッド（頭の側。pet_sleep_with_owner）
    pub sleeping: Option<[i32; 3]>,
    /// 透明化している・着ている防具の数（is_hidden_when_invisible で見つかりにくくなる。custom_ai.rs）
    pub invisible: bool,
    pub armor: u8,
    /// 体の幅の半分（人は 0.3。狙っているモブの写しはそのモブの幅: mobfight.rs）
    pub half: f32,
    /// 金の防具を着けている・ピグリンが怒る箱を開けている（piglin.rs）
    pub gold: bool,
    pub guarded: bool,
    /// 取引の画面を開いている相手（村人・行商人の番号）
    pub trading: Option<u64>,
    /// しゃがんでいる・かぶっているモブの頭（ai::veiled）
    pub sneaking: bool,
    pub skull: u8,
    /// 体の高さ（撃つ弾は体の真ん中を狙う: ai::chest）
    pub tall: f32,
}

/// AI が決めた、ほかを触る動き（あとでまとめて行う）。
pub enum Action {
    Melee { mob: u64, target: ConnId, dmg: f32 },
    Shoot { mob: u64, to: [f32; 3] },
    Explode { mob: u64 },
    Lay { mob: u64, item: String },
    EatGrass { mob: u64, at: [i32; 3] },
    /// エンダーマンがブロックを持ち上げる（take）・置く
    EnderBlock { mob: u64, at: [i32; 3], take: bool },
    Sound { mob: u64, name: &'static str },
    /// 声ではない音（目の高さではなく at で鳴る）。named は、種類の名前と子の印を付けるか
    Noise { mob: u64, name: &'static str, at: [f32; 3], named: bool },
    /// エンダーマンが跳んだ（BDS 12/8: LevelEvent 1018 を元の場所と先に。LevelSoundEvent の teleport は送らない）
    Teleported { mob: u64, from: [f32; 3] },
    /// 新しいモブの動き（newmob.rs）
    New { mob: u64, act: newmob::Act },
}

pub struct Mobs {
    pub list: crate::game::redstone::kind::Map<u64, Mob>,
    pub arrows: HashMap<u64, Arrow>,
    /// 記録の矢・トライデントを読み戻したチャンク (次元, x, z)（store_chunk が記録の分を今のもので置き換えてよい）
    pub shots_read: HashSet<(i32, i32, i32)>,
    /// 読んでいないチャンクの記録へ書いて手放した矢・トライデント（store_chunk）。見えていた人へ消すパケットを次の tick で送る
    shots_gone: Vec<(u64, HashSet<ConnId>)>,
    /// 投げた物（雪玉・卵・パール・ポーション・瓶）
    pub thrown: HashMap<u64, thrown::Thrown>,
    /// 飛んでいるエンダーアイと、要塞の場所（eye.rs）
    pub eyes: Vec<eye::Eye>,
    pub strongholds: eye::Strongholds,
    /// 釣りの浮き（fishing.rs）
    pub hooks: HashMap<u64, fishing::Hook>,
    /// 花火のロケット
    pub rockets: HashMap<u64, firework::Rocket>,
    /// 火のついた TNT
    pub tnt: HashMap<u64, tnt::Primed>,
    /// 落ちているブロック（falling.rs）と、着いてブロックの tick が置くのを待っている物
    pub falling: HashMap<u64, falling::Falling>,
    pub falling_landed: Vec<falling::Landed>,
    /// 残留ポーションの雲
    pub clouds: HashMap<u64, cloud::Cloud>,
    /// 雷（1 秒で消す）
    pub bolts: Vec<lightning::Bolt>,
    /// 死んだときに起きる効果（風の力・機織り・滲み出し。effect_fx.rs）
    pub bursts: Vec<effect_fx::Burst>,
    /// 記録を読み込んだチャンク（次元, x, z）
    loaded: crate::game::redstone::kind::Set<(i32, i32, i32)>,
    /// まだ無かった（地形生成の途中の）チャンクと、調べた tick。20 tick は調べ直さない（12/12: 散らばった 200 人で
    /// 生成待ちのチャンクを毎 tick 数万回ワールドの錠を取って調べていた。本体の約 1 割）
    unready: crate::game::redstone::kind::Map<(i32, i32, i32), u64>,
    /// 読み込みが 1 回で終わらなかった（次の tick に続きをやる）
    load_more: bool,
    /// プレイヤーの近く（tick-distance の中）のチャンク。人のいるチャンクが変わったときだけ作り直す
    near_set: crate::game::redstone::kind::Set<(i32, i32, i32)>,
    near_key: Vec<(i32, i32, i32)>,
    /// エヴォーカーの牙と、呼んだヴェックスの寿命（evoker.rs）
    pub magic: evoker::Magic,
    /// いまいるモブが嫌う相手の印（avoid::scan）
    dread: u16,
    /// 地上の地形の写し（ネザー・エンドは terrain_x）
    pub terrain: Terrain,
    pub terrain_x: [Terrain; crate::game::dim::SLOTS - 1],
    rng: Rng,
    pub tick: u64,
    buf: Vec<[f32; 6]>,
    /// 計測（直近の 1 tick のマイクロ秒・動かした数）
    pub last_us: u128,
    pub last_active: usize,
    sum_us: u128,
    max_us: u128,
    /// 自然に湧かせた試み: [試した, 範囲の外, 立てる所が無い, 近すぎる, 合うモブが無い, 湧いた]
    spawn_why: [u32; 6],
    /// エンダードラゴン戦（dragon.rs）
    pub fight: dragon::Fight,
    /// 襲撃・パトロール・エヴォーカーの魔法（raid.rs）
    pub raids: raid::Raids,
    /// 湧くための明るさ・バイオーム（次元ごと。light.rs）
    pub light: [light::Light; 3],
    /// スカルク・トライアルチャンバー・巣・卵（newmob.rs）
    pub newworld: newmob::World,
    /// 村の暮らし（vlife.rs）
    pub village: vlife::Village,
    /// 鳴った鐘・光る襲撃者（bell.rs）
    pub bells: bell::Bells,
    /// ファントムが湧くか次に見る tick（phantom.rs）
    pub phantom_at: u64,
    /// 結び目の UniqueID（保存の LeasherID）→ runtime id
    pub knot_keys: HashMap<i64, u64>,
    /// 保存の UniqueID → runtime id（LinksTag の乗り手を探す。ride::resolve_links）
    pub uid_rid: HashMap<i64, u64>,
    /// 保存から読むとき、前と同じ番号（保存の UniqueID）で出す（spawn_ex が使って消す）。12/8: 再起動のたびに
    /// 番号が変わり、スクリプトの Entity.id と動的プロパティが外れていた（Earth のゲートのモンスターが使う）
    pub reuse_rid: Option<u64>,
    /// BDS のワールドにある絵画・結び目（hanging.rs）
    pub bds: hanging::Bds,
    /// 爆発の煙と音を送った数（tick, (次元, チャンク x, z) → 数）。同じ tick・同じチャンクは BOOM_FX_PER_CHUNK まで
    boom_fx: (u64, crate::game::redstone::kind::Map<(i32, i32, i32), u8>),
    /// 爆発で消したブロック（次元ごと）。Some の間（tnt::tick の爆発の間）は送らずに溜め、終わりにまとめて送る
    pub(super) boom_blocks: Option<Vec<(i32, [i32; 3], u32)>>,
    /// いまの爆発は TNT（ブロック・トロッコ）か。呼ぶ側が立てて、終わったら下ろす（壊したブロックが全部落ちる）
    pub boom_tnt: bool,
    /// いまの爆発の (傷の距離を測る点, 殴られたときの飛び 0.4 も足すか)。爆発の中心（壊す光線・見えている割合・押す向き）と違うときだけ、
    /// 呼ぶ側が立てる（explode が取り出す）。BDS 1.26.70.3 12/24 bp/KaroTn1・KaroTn2・KaroTn3: TNT は中心が底 + 0.061・距離は真ん中（底 + 0.49）
    /// から、クリーパーは中心が足元・距離は足元 + 1.62 から、TNT 付きトロッコは中心が底・距離は位置（底 + 0.35）から
    /// （ゴーレムの傷 7 点・土の穴の段ごとの数・段の上のウシとニワトリと人の傷 38 件から。前はどれも同じ点で、クリーパーの穴は広く浅かった）
    pub(super) boom_from: Option<([f32; 3], bool)>,
    /// いまの爆発の、スクリプトの explosion に渡す source（TNT・TNT 付きトロッコ。モブは explode の source から作る）。explode が取り出す。
    /// BDS 1.26.70.3 12/24 bp/KaroMc1: minecraft:tnt・minecraft:tnt_minecart が入る。前は undefined だった
    pub(super) boom_src: Option<serde_json::Value>,
    /// いまの爆発で傷つけないモブ（出てきたウィザー自身。wither.rs が立てて下ろす）
    pub boom_skip: Option<u64>,
    /// いまの爆発で壊すブロックの爆発耐性の上限（青い頭蓋骨の max_resistance 4）と、壊さないブロック（wither::immune）を見るか
    pub boom_max_res: Option<f32>,
    /// 押し合い（push.rs）
    pub push: push::Push,
    /// チャンクの記録から読んだ落とし物（minecraft:item）。mobs::tick が Entities::items へ出す（entities.rs restore_item）
    found_items: Vec<(i32, Compound)>,
    /// 手元で扱っている落とし物のうち、まだ読んでいないチャンクの記録に書いてある番号（前の本体から引き継いだ物・保存で書いた物）。
    /// 出すのは手元の記録だけ
    held_items: HashMap<(i32, i32, i32), HashSet<u64>>,
}

impl Default for Mobs {
    fn default() -> Self {
        Self { load_more: false, held_items: HashMap::new(), list: Default::default(), arrows: HashMap::new(), shots_read: Default::default(), shots_gone: vec![], thrown: HashMap::new(), eyes: vec![], strongholds: Default::default(), hooks: HashMap::new(), rockets: HashMap::new(), tnt: HashMap::new(), falling: HashMap::new(), falling_landed: vec![], clouds: HashMap::new(), bolts: vec![], bursts: vec![], loaded: Default::default(), unready: Default::default(), near_set: Default::default(), near_key: vec![], terrain: Terrain::default(), terrain_x: Default::default(), rng: Rng::new(), tick: 0, buf: vec![], last_us: 0, last_active: 0, sum_us: 0, max_us: 0, spawn_why: [0; 6], fight: Default::default(), raids: Default::default(), magic: Default::default(), dread: 0, light: Default::default(), newworld: Default::default(), village: Default::default(), bells: Default::default(), phantom_at: 0, knot_keys: HashMap::new(), uid_rid: HashMap::new(), reuse_rid: None, bds: Default::default(), boom_fx: Default::default(), boom_blocks: None, boom_tnt: false, boom_from: None, boom_src: None, boom_skip: None, boom_max_res: None, push: Default::default(), found_items: vec![] }
    }
}

fn byte_angle(a: f32) -> u8 {
    ((a.rem_euclid(360.0)) / 360.0 * 256.0) as i32 as u8
}

pub fn dbg() -> bool {
    std::env::var_os("KARO_DEBUG").is_some()
}

// ---- パケット ----

/// BDS 1.26.70.3 が馬・ロバ・ラバ・ゾンビホースに送る BuoyancyData（121。12/24 bp/KaroSn1。horse.json ほかの minecraft:buoyant）。スケルトンホースには無い。
/// 乗っている間はクライアントが馬を動かすので、これが無いと、乗ったまま深い水に入ると浮かない（クライアントの動きは確かめていない）
const HORSE_BUOYANCY: &str = "{\"apply_gravity\":false,\"base_buoyancy\":1.0,\"big_wave_probability\":0.02999999932944775,\"big_wave_speed\":10.0,\"can_auto_step_from_liquid\":true,\"drag_down_on_buoyancy_removed\":0.0,\"liquid_blocks\":[\"minecraft:water\",\"minecraft:flowing_water\",\"minecraft:lava\",\"minecraft:flowing_lava\"],\"movement_type\":\"bobbing\"}\n";

/// 水に浮く馬の仲間
fn buoyant_horse(d: &MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" | "minecraft:zombie_horse")
}

/// BDS 1.26.70.3 がボートに送る BuoyancyData（121）。そのままの文字列
const BOAT_BUOYANCY: &str = r#"{"apply_gravity":true,"base_buoyancy":1.0,"big_wave_probability":0.02999999932944775,"big_wave_speed":10.0,"can_auto_step_from_liquid":false,"drag_down_on_buoyancy_removed":0.0,"liquid_blocks":["minecraft:water","minecraft:flowing_water"],"movement_type":"waves"}"#;

impl Mob {
    /// 乗っている人（乗った順: 操る人 → 2 人目 → …）
    pub fn people(&self) -> impl Iterator<Item = (ConnId, u64)> + '_ {
        self.rider.into_iter().chain(self.passengers.iter().copied())
    }

    /// 乗っている人の数
    pub fn rider_count(&self) -> usize {
        self.rider.is_some() as usize + self.passengers.len()
    }

    /// 席を使っている数（人 + 乗っているモブ）
    pub fn seated(&self) -> usize {
        self.rider_count() + self.mob_riders as usize
    }

    /// 体力の最大（個体ごとの値があればそれ。ウィザーは難しさで変わる。ほかは定義の値）
    /// 体力の最大。体力増強 1 段で +4（BDS 1.26.70.3: 牛に health_boost 5 段で 10→30・1 段で 14。12/13 測った）
    pub fn max_hp(&self) -> f32 {
        wither::max_hp(self) + 4.0 * self.effects.level(crate::game::effects::HEALTH_BOOST) as f32
    }
    /// 体力増強が付いた・外れたあと: 体力を最大までに切り詰め、最大を知らせる（BDS は付いたとき 10/30・外れたとき 10/10 を送る）
    fn max_hp_changed(&mut self, out: &mut Outbox) {
        let max = self.max_hp();
        self.health = self.health.min(max);
        send_to(out, &self.viewers, &pk::update_attributes(self.rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: self.health.max(0.0), default: max }], 0));
    }
    pub fn def(&self) -> &'static MobDef {
        self.stats
    }
    /// 中で持つ位置（通信の位置）が、箱の底よりどれだけ上か。ボート 0.375・トロッコ 0.35（BDS 1.26.70.3: location は箱の底。
    /// spawnEntity で y = 8 に出すと location は 7.63・7.65 になる 12/22）
    pub fn base_off(&self) -> f32 {
        match self.def().vehicle {
            Some(defs::VehicleKind::Boat) => 0.375,
            Some(defs::VehicleKind::Minecart) => 0.35,
            _ => 0.0,
        }
    }
    pub fn center(&self) -> [f32; 3] {
        [self.pos[0], self.pos[1] + self.size().1 / 2.0, self.pos[2]]
    }
    /// 目の高さ（足元から）
    pub fn head(&self) -> f32 {
        // シュルカー: BDS は大きさを 0.6 × 1.8 と送るが、体は 1 × 1 のマス（1.53 だと上のブロックの中から見ていて、
        // 天井のある罠では人が見えず撃たなかった）。閉じているときの目は 0.392
        if self.def().id == shulker::ID {
            return 0.392;
        }
        self.size().1 * defs::head_rate(&self.def().id)
    }
    pub fn eye(&self) -> [f32; 3] {
        [self.pos[0], self.pos[1] + self.head().max(0.02), self.pos[2]]
    }
    pub fn chunk(&self) -> (i32, i32) {
        ((self.pos[0].floor() as i32) >> 4, (self.pos[2].floor() as i32) >> 4)
    }
    /// 統合版の人へ送っている印（0〜63・64〜127）。Java の人に見せる姿もこれで決める（java/mob_look.rs）
    pub(crate) fn looks(&self) -> [i64; 2] {
        [self.flags(), self.ai.x.hi | look::fixed2(self.def()) | vlife::sleep_flags(self) | bp_parts::flags2(self)]
    }
    /// 火が効かない（心臓から出たクリーキングも: creaking.json の spawned_by_creaking_heart の fire_immune）
    pub(crate) fn fireproof(&self) -> bool {
        self.def().fire_immune || heart::guarded(self)
    }
    fn flags(&self) -> i64 {
        let d = self.def();
        let mut f: i64 = (1 << 35) | ((d.collide as i64) << 48) | look::fixed(d); // 息をしている・当たり判定・重力（49）ほか
        // BDS 1.26.70.3 と同じ印（12/10 tools/use-cmp/mobmeta.py）: 火が効かない 50・乗り物は積み重なる 37（上に立てる）
        if self.fireproof() {
            f |= 1 << 50;
        }
        if d.vehicle.is_some() && d.id != "minecraft:command_block_minecart" {
            f |= 1 << 37;
        }
        // 釣り竿で操られて進んでいる豚・ストライダー: 動いている 34（BDS 1.26.70.3 は乗って進む間だけ立てる）
        if self.rider.is_some() && ride::server_driven(self) && self.vel[0].hypot(self.vel[2]) > 0.003 {
            f |= 1 << 34;
        }
        // 人が操縦しているハッピーガスト: 速さ（上下も）の 2 乗が 0.001 を超える間（BDS 1.26.70.3: 0.029 で消え、0.034 で付いた）。vel は抵抗 0.91 を掛けたあと
        if self.rider.is_some() && d.special == newmob::Special::HappyGhast && self.vel.iter().map(|v| v * v).sum::<f32>() > 0.001 * 0.91 * 0.91 {
            f |= 1 << 34;
        }
        // 釣り竿のブースト中は走る印 3（BDS 1.26.70.3）
        if self.item_boost.0 > self.age {
            f |= 1 << 3;
        }
        if d.custom.is_some() {
            if d.climbs {
                f |= 1 << 19;
            }
            // BDS と同じ印（bpcap で撮った）: navigation の can_walk 22・input_ground_controlled 44（KeyboardControlled）・
            // can_power_jump 45・inventory の private 54（ContainerPrivate）
            if let Some(x) = d.bpx.as_deref() {
                if x.navx.is_some_and(|n| n.can_walk) {
                    f |= 1 << 22;
                }
                if x.input_ground == Some(true) {
                    f |= 1 << 44;
                }
                if x.power_jump == Some(true) {
                    f |= 1 << 45;
                }
                if x.inventory.is_some_and(|i| i.1) {
                    f |= 1 << 54;
                }
            }
        }
        if self.fire_ticks > 0 && !self.fireproof() {
            f |= 1;
        }
        if self.ai.fuse >= 0 {
            f |= 1 << 10; // 火が付いた（クリーパー）
        }
        if self.charged {
            f |= 1 << 9; // 帯電（POWERED）
        }
        if self.sheared {
            f |= 1 << 31;
        }
        if self.name.is_some() {
            f |= (1 << 14) | (1 << 15);
        }
        if d.brain == Brain::Enderman && self.ai.angry_until > self.age {
            f |= 1 << 25;
        }
        if self.love > 0 {
            f |= 1 << 7;
        }
        if self.saddled {
            f |= 1 << 8;
            // 鞍を付けた乗り物の印（BDS 1.26.70.3）: 乗った人が動かす 44・馬の仲間は溜めて跳ぶ 45・ラクダとオウムガイは突進 46
            if d.custom.is_none() && d.ride.as_ref().is_some_and(|r| r.control == defs::Control::Ground) {
                f |= 1 << 44;
                f |= if matches!(d.id.as_str(), "minecraft:camel" | "minecraft:camel_husk" | "minecraft:nautilus" | "minecraft:zombie_nautilus") { 1 << 46 } else { 1 << 45 };
            }
        }
        // 初めから手なずけ済みの印が立つもの（minecraft:is_tamed）
        if matches!(d.id.as_str(), "minecraft:camel" | "minecraft:happy_ghast") {
            f |= 1 << 28;
        }
        // 飛ぶ 21・歩ける 22（BDS 1.26.70.3 のハッピーガスト。22 は大人だけ）
        if d.special == newmob::Special::HappyGhast {
            f |= if self.is_baby() { 1 << 21 } else { (1 << 21) | (1 << 22) };
        }
        // 落ちる 49: 道を飛んでいない間のオウム（BDS 1.26.70.3 12/24 bp/KaroFl1）
        if fly::heavy(self) {
            f |= 1 << 49;
        }
        // オタマジャクシも子供の印が付く（BDS。大きさは変えない = life.rs の scale）
        if self.is_baby() {
            f |= 1 << 11;
        }
        if self.tamed {
            f |= 1 << 28;
        }
        if self.leash.is_some() || self.knot.is_some() {
            f |= 1 << 30;
        }
        if self.ai.tempted.is_some() {
            f |= 1 << 6;
        }
        // コマンド・スクリプト・ドラゴンの柱の水晶は台つき、人が置いた物は台なし
        if !self.no_base && d.id == crystal::ID {
            f |= 1 << 38; // 台を見せる（ShowBottom）
        }
        if self.chested {
            f |= 1 << 36;
        }
        if self.convert_at > 0 {
            f |= 1 << 40; // 震える（治している最中のゾンビ村人）
        }
        if self.mount.is_some() && self.ai.jockey_seat.is_some() {
            f |= 1 << 2; // 乗っている（ジョッキー。jockey.rs）
        }
        f | self.ai.x.lo | evoker::casting(self).0
    }
    fn write_meta(&self, w: &mut Writer) {
        let d = self.def();
        let ty = |w: &mut Writer, key: u32, t: u32| {
            w.varu32(key).varu32(t).u8(t as u8);
        };
        let custom = d.custom.is_some();
        let villager = (self.trade.is_some() && d.id != "minecraft:zombie_villager_v2") || !d.professions.is_empty();
        // FlagsTwo（92）: 新しいモブの印・眠っている村人
        // 行動パックのモブも（暮らしの振る舞いの印: 眠る・祝う・眺める・死んだふりなど。custom_ai/life.rs）
        // ボートは Collidable（121 = FlagsTwo の 57）: 人が上に立てる・すり抜けない。BDS 1.26.70.3 の boat は 92 = 1<<57（12/21 boat-1218 meta-b）。
        // 無いと実機はすり抜けて、人に押されて横へ動いた（12/21 かろん）
        let boat = d.vehicle == Some(defs::VehicleKind::Boat);
        let flags2 = self.ai.x.hi | look::fixed2(d) | vlife::sleep_flags(self) | bp_parts::flags2(self) | ((boat as i64) << 57)
            // ハーネスを付けたハッピーガスト: 乗った人が動かす印（122 WASDAirControlled・123・125 上下の操作）。BDS 1.26.70.3 12/23 は
            // ハーネスを付けた tick に立つ。無いと、乗れてもクライアントが動かさない（12/22 #1545「乗れるが動かせない」）
            | if d.special == newmob::Special::HappyGhast && self.decor.is_some() { GHAST_DRIVE } else { 0 };
        let has_flags2 = d.special != newmob::Special::None || villager || custom || bp_parts::has_flags2(self) || boat;
        let sleeping = vlife::is_sleeping(self);
        // ウィザー: 出てくる間の残り・3 つの頭の相手（wither.rs）。ガーディアン: レーザーの相手（guardian.rs）
        let wb = wither::meta(self);
        let beam = (d.special == newmob::Special::Guardian || (custom && self.ai.x.beam_uid != 0)).then(|| guardian::beam_target(self));
        let n = 9 + if self.stand.is_some() { armor_stand::META_KEYS } else { 0 } + self.name.is_some() as u32 + d.explode.is_some() as u32 + self.owner.is_some() as u32 + (self.leash.is_some() || self.knot.is_some()) as u32 + 3 * villager as u32
            + if custom { 2 } else { 0 }
            + self.beam.is_some() as u32
            + has_flags2 as u32
            + (!custom && self.skin != 0) as u32
            + (!custom && self.mark != 0) as u32
            + (self.color2 != 0) as u32
            + (d.id == "minecraft:goat") as u32
            + (d.id == evoker::ID) as u32
            + (d.id == "minecraft:blaze" || d.id == "minecraft:ghast") as u32
            + ai::crossbow_mob(d) as u32
            + (self.def().brain == Brain::Enderman) as u32
            + if wb.is_some() { 5 } else { 0 }
            + beam.is_some() as u32
            + 5 * (d.id == npc::ID) as u32
            + tame::meta_count(self)
            + ambient::meta_count(self)
            + bp_parts::meta_count(self)
            + shulker::meta_count(self)
            + self.ai.jockey_seat.is_some() as u32
            + 5 * (self.ai.jockey_seat.is_none() && self.ai.ride_seat.is_some()) as u32
            + 2 * (d.vehicle == Some(defs::VehicleKind::Boat)) as u32
            + 2 * buoyant_horse(d) as u32
            + 2 * (d.special == newmob::Special::Warden) as u32
            + 3 * vehicle_box(&d.id).is_some() as u32;
        w.varu32(n);
        if let Some((kind, size)) = vehicle_box(&d.id) {
            // 入れ物の種類（44・byte）・枠の数（45）・強さごとの追加（46）。前は送っていなかった（12/23 #1610 で BDS と見比べた）
            ty(w, 44, 0);
            w.u8(kind);
            ty(w, 45, 2);
            w.vari32(size);
            ty(w, 46, 2);
            w.vari32(0);
        }
        if d.vehicle == Some(defs::VehicleKind::Boat) {
            // 水に浮く（IsBuoyant 119・BuoyancyData 121。BDS 1.26.70.3 の boat と同じ値: 12/21 boat-1218 meta-b）。
            // 乗っている間はクライアントがボートを動かす。これが無いとクライアントは浮かせず、乗った瞬間に沈み、降りると上がっていた（12/21 かろん）
            ty(w, 119, 0);
            w.u8(1);
            ty(w, 121, 4);
            w.string(BOAT_BUOYANCY);
        }
        if buoyant_horse(d) {
            ty(w, 119, 0);
            w.u8(1);
            ty(w, 121, 4);
            w.string(HORSE_BUOYANCY);
        }
        if d.special == newmob::Special::Warden {
            // 心音の間と音（HeartbeatIntervalTicks 125・HeartbeatSoundEvent 126）。クライアントが自分で鳴らす。前は送っていなくて、心音が無かった
            ty(w, 125, 2);
            w.vari32(ambient::heartbeat(ambient::top_anger(self)));
            ty(w, 126, 2);
            w.vari32(ambient::HEARTBEAT_SOUND);
        }
        if d.id == npc::ID {
            // BDS 1.26.70.3: 39 HasNPC（これが無いとクライアントは NPC と思わず、触っても編集画面を出さない）・40・41・100・112（npc.rs）
            let n = self.npc.as_deref().cloned().unwrap_or_default();
            ty(w, 39, 0);
            w.u8(1);
            ty(w, 40, 4);
            w.string(npc::NPC_DATA);
            ty(w, 41, 4);
            w.string(&n.actions);
            ty(w, 100, 4);
            w.string(&n.interact);
            ty(w, 112, 4);
            w.string(&n.raw_name);
        }
        // 効果の粒（131 = VisibleMobEffects。BDS 1.26.70.3 は 8・9 番（色・環境）を送らない。effects::Effects::visible）
        ty(w, 131, 7);
        w.vari64(self.effects.visible());
        shulker::write_meta(self, w);
        ty(w, 0, 7);
        w.vari64(self.flags());
        ty(w, 2, 2);
        w.vari32(self.variant);
        ty(w, 3, 0);
        w.u8(self.color as u8);
        if let Some(name) = &self.name {
            ty(w, 4, 4);
            w.string(name);
        }
        if let Some(o) = self.owner {
            // 飼い主（飼う動物は保存の鍵ではなく、今の runtime id。tame.rs）
            ty(w, 5, 7);
            w.vari64(if self.ai.x.owner_rid != 0 { self.ai.x.owner_rid as i64 } else { o });
        }
        ty(w, 7, 1);
        w.i16(300);
        if let Some(b) = self.beam {
            // エンドクリスタルの光線（BlockTarget。BlockPos = varint ×3）
            ty(w, 47, 6);
            w.vari32(b[0]).vari32(b[1]).vari32(b[2]);
        }
        if let Some(uid) = self.leash.map(|l| l.1).or(self.knot) {
            ty(w, 37, 7);
            w.vari64(uid as i64);
        }
        let k = self.scale();
        ty(w, 38, 3);
        // バニラのモブ: 大人は定義の大きさ（ネコ 0.8・ウサギ 0.6・ウィザースケルトン 1.2）・子供は子供の大きさ（そのままの値）
        w.f32(if custom || !self.is_baby() { k * d.scale } else { k });
        ty(w, 42, 1);
        w.i16(300);
        // 眠っている村人は当たりを小さく（BDS 1.26.70.3: 幅 1・高さ 0.3。vlife.rs）
        let (mut bw, mut bh) = if sleeping { (vlife::SLEEP_W, vlife::SLEEP_H) } else { self.raw_size() };
        // 体の箱がほとんど無く（幅 0.2 未満）、当たりの箱（custom_hit_test）だけで触らせる独自モブは、クライアントへ送る大きさを当たりの箱に合わせる。
        // 当たりの箱そのもの（118）は送らない（下の custom の所）ので、送らないとクライアントは 0.01 の箱でしか狙えない
        // （12/16 運営: HUB のペットを撫でられない・一瞬撫でれた。ペットは collision_box 0.01・custom_hit_test 0.7×0.8）。
        // ゲート（体の箱 1〜2）は変えない
        if custom && !sleeping && bw < 0.2 && !d.hitboxes.is_empty() {
            bw = d.hitboxes.iter().map(|b| b.w).fold(bw, f32::max);
            bh = d.hitboxes.iter().map(|b| b.pivot[1] + b.h * 0.5).fold(bh, f32::max);
        }
        // 53・54 は 38（大きさ）を掛ける前の値。クライアントが掛ける（BDS 1.26.70.3 の AddActor を 50 種で見た 12/22: 子牛は 0.5・0.9・1.3）。
        // 前は掛けてから送っていて、子供のモブの当たりがクライアントで半分の半分になっていた
        ty(w, 53, 3);
        w.f32(bw);
        ty(w, 54, 3);
        w.f32(bh);
        if let Some((_, fuse, _)) = d.explode {
            ty(w, 55, 2);
            w.vari32(if self.ai.fuse >= 0 { (fuse * 20.0) as i32 - self.ai.fuse } else { (fuse * 20.0) as i32 });
        }
        if !custom && self.mark != 0 {
            // 村人の種類（バイオームの服）・馬の模様・熱帯魚の柄
            ty(w, 43, 2);
            w.vari32(self.mark);
        }
        if !custom && self.skin != 0 {
            ty(w, 104, 2);
            w.vari32(self.skin);
        }
        if self.color2 != 0 {
            ty(w, 82, 0);
            w.u8(self.color2 as u8);
        }
        if d.id == "minecraft:blaze" || d.id == "minecraft:ghast" {
            // 溜めている（BDS 1.26.70.3: 撃つ前 4 秒だけ 22 = 1・flags 27 番。12/14 撮った）
            ty(w, 22, 0);
            w.u8((self.ai.x.lo & (1 << 27) != 0) as u8);
        }
        if ai::crossbow_mob(d) {
            // クロスボウの装填の量（22・byte。BDS 1.26.70.3 のピリジャー: 込める 25 tick の間 5・10・15 … 121・127、次の tick に 0。12/24 bp/KaroSn1）
            ty(w, 22, 0);
            w.u8((self.ai.xb as u32 * 127 / ai::XB_CHARGE as u32).min(127) as u8);
        }
        if d.id == evoker::ID {
            // 唱えている呪文の色（77）
            ty(w, 77, 2);
            w.vari32(evoker::casting(self).1);
        }
        if d.id == "minecraft:goat" {
            // 角の数（BDS は大人 2。送らないとクライアントは角なしで描く）
            ty(w, 122, 2);
            w.vari32(goat::horns(self));
        }
        if custom {
            // 見た目を選ぶ値（variant は上の 2 = self.variant。custom::refresh が表の値を入れる）
            ty(w, 43, 2);
            w.vari32(d.mark_variant);
            ty(w, 104, 2);
            w.vari32(d.skin_id);
            // custom_hit_test（当たりの箱 118）は送らない。12/14 Earth: BDS 1.26.70.3 と同じバイト列の 118 を送ると、実機は
            // ハンターのゲートを狙えず（照準・右クリック・左クリックとも素通り）、ゲートに入れなかった。送らない版を実機で試すと触れた。
            // クライアントの当たりは collision_box（53/54）になる。殴る判定はサーバーの anticheat/combat.rs が hitboxes で見続ける
        }
        if has_flags2 {
            // flags の 64 番から（FlagsTwo: 出てくる・潜る・ソニックブーム・ダッシュの待ち・村人が眠る 76 など）
            ty(w, 92, 7);
            w.vari64(flags2);
        }
        // 眠っている村人のベッド（BedPosition 28）は送らない（BDS 1.26.70.3 も送らない。旗 76 と当たりの大きさだけ）
        if let Some((inv, uids, aerial)) = wb {
            // InvulnerableTicks（48）・TargetA/B/C（49〜51。無しは -1）・AerialAttack（52。半分以下で 0）
            ty(w, 48, 2);
            w.vari32(inv);
            for (i, u) in uids.iter().enumerate() {
                ty(w, 49 + i as u32, 7);
                w.vari64(*u);
            }
            ty(w, 52, 1);
            w.i16(aerial as i16);
        }
        if let Some(u) = beam {
            // Target（6）: レーザーの相手
            ty(w, 6, 7);
            w.vari64(u);
        }
        if self.def().brain == Brain::Enderman {
            // エンダーマンの CarryBlockRuntimeID は BDS ではいつも空気（持っているブロックは手の物 MobEquipment で見せる。12/8 gt-join griefender）
            ty(w, 23, 2);
            w.vari32(AIR_HASH);
        }
        tame::write_meta(self, w);
        ambient::write_meta(self, w);
        bp_parts::write_meta(self, w);
        if let Some(seat) = self.ai.jockey_seat {
            // 乗っている席（RiderSeatPosition。人が乗るときの 56 と同じ。jockey.rs）
            ty(w, 56, 8);
            w.vec3(seat);
        } else if let Some((seat, lock, rot)) = self.ai.ride_seat {
            // ボート・トロッコなどの席（ride.rs の mob_riders。BDS 1.26.70.3 と同じ 56〜60。人の席は packets.rs）
            ty(w, 56, 8);
            w.vec3(seat);
            ty(w, 57, 0);
            w.u8(lock.is_some() as u8);
            ty(w, 58, 3);
            w.f32(lock.unwrap_or(181.0));
            ty(w, 59, 0);
            w.u8(rot.is_some() as u8);
            ty(w, 60, 3);
            w.f32(rot.unwrap_or(0.0));
        }
        if let Some(st) = &self.stand {
            // 防具立て: StructuralIntegrity・HurtTime・HurtDirection・姿勢（PoseIndex）
            armor_stand::write_meta(st, w);
        }
        if villager {
            // 取引の段（101 今の段・102 最高の段・103 経験）
            let (tier, exp) = self.trade.as_ref().map(|t| (t.tier(), t.exp)).unwrap_or((0, 0));
            ty(w, 101, 2);
            w.vari32(tier);
            ty(w, 102, 2);
            w.vari32(4);
            ty(w, 103, 2);
            w.vari32(exp);
        }
    }
    fn add_packet(&self) -> Vec<u8> {
        if let Some(p) = hanging::add_packet(self) {
            return p;
        }
        let d = self.def();
        packet(13, |w| {
            w.vari64(self.rid as i64).varu64(self.rid).string(&d.id);
            let [yaw, head, body] = shulker::sent_yaw(self).unwrap_or([self.yaw, self.head_yaw, self.yaw]);
            w.vec3(self.pos).vec3(self.vel).f32(self.pitch).f32(yaw).f32(head).f32(body);
            // 体力（クライアントの表示用）と、馬の跳ぶ力（クライアントが跳ぶのを予測する）
            let jump = self.jump_strength > 0.0;
            // バニラの乗れるモブも同じ（BDS 1.26.70.3 12/22: ハッピーガストの AddActor に movement 0.016 ほか。前は体力だけで、
            // 乗った人のクライアントが動かす速さを知らなかった）
            if d.custom.is_some() || (d.ride.is_some() && d.vehicle.is_none()) {
                // 行動パックのモブ: BDS 1.26.66 と同じ属性・同じ順（gt-join bpcap で撮った）。乗ったクライアントは movement と horse.jump_strength で動きを予測する
                let x = d.bpx.as_deref();
                w.varu32(9 + jump as u32);
                w.string("minecraft:health").f32(0.0).f32(self.health.max(0.0)).f32(wither::max_hp(self));
                w.string("minecraft:movement").f32(0.0).f32(self.move_speed.filter(|_| d.custom.is_none()).unwrap_or(d.speed)).f32(f32::MAX);
                w.string("minecraft:underwater_movement").f32(0.0).f32(x.and_then(|x| x.underwater_speed).unwrap_or(0.02)).f32(f32::MAX);
                w.string("minecraft:lava_movement").f32(0.0).f32(x.and_then(|x| x.lava_speed).unwrap_or(0.02)).f32(f32::MAX);
                w.string("minecraft:absorption").f32(0.0).f32(0.0).f32(16.0);
                // luck（行動パックの部品の値。無ければ 0）
                w.string("minecraft:luck").f32(-1024.0).f32(x.and_then(|x| x.parts.luck).unwrap_or(0.0)).f32(1024.0);
                if jump {
                    w.string("minecraft:horse.jump_strength").f32(0.0).f32(self.jump_strength).f32(f32::MAX);
                }
                w.string("minecraft:friction_modifier").f32(0.0).f32(x.and_then(|x| x.friction_mod).unwrap_or(1.0)).f32(256.0);
                w.string("minecraft:bounciness").f32(0.0).f32(x.and_then(|x| x.bounce).unwrap_or(0.0)).f32(1.0);
                w.string("minecraft:air_drag_modifier").f32(0.0).f32(x.and_then(|x| x.air_drag).unwrap_or(1.0)).f32(256.0);
            } else {
                w.varu32(1 + jump as u32);
                w.string("minecraft:health").f32(0.0).f32(self.health.max(0.0)).f32(wither::max_hp(self));
                if jump {
                    w.string("minecraft:horse.jump_strength").f32(0.0).f32(self.jump_strength).f32(2.0);
                }
            }
            self.write_meta(w);
            custom::write_props(self, w); // entity properties
            // 乗っている人（protocol/entity_link.go）
            let links: Vec<(u64, u8)> = self.rider.map(|r| (r.1, 1)).into_iter().chain(self.passengers.iter().map(|p| (p.1, 2))).collect();
            w.varu32(links.len() as u32);
            for (uid, ty) in links {
                w.vari64(self.rid as i64).vari64(uid as i64).u8(ty).bool(true).bool(false).f32(0.0);
            }
            w.bool(false);
        })
    }
    /// 移動の速さの属性（UpdateAttributes。乗った人のクライアントはこの値で馬などを動かす）
    pub(crate) fn speed_packet(&self, v: f32) -> Vec<u8> {
        crate::proto::packets::update_attributes(self.rid, &[crate::proto::packets::Attr { name: "minecraft:movement", min: 0.0, max: f32::MAX, value: v, default: self.def().speed }], 0)
    }
    fn meta_packet(&self, tick: u64) -> Vec<u8> {
        packet(39, |w| {
            w.varu64(self.rid);
            self.write_meta(w);
            custom::write_props(self, w);
            w.varu64(tick);
        })
    }
    pub(crate) fn move_packet(&self, teleport: bool) -> Vec<u8> {
        let flags = (self.on_ground as u8) | if teleport { 2 } else { 0 };
        packet(18, |w| {
            w.varu64(self.rid).u8(flags).vec3(self.pos).u8(byte_angle(self.pitch)).u8(byte_angle(self.yaw)).u8(byte_angle(self.head_yaw));
        })
    }

    /// MoveActorDelta（111。BDS 1.26.66 と同じ形: 変わった所だけ。位置は f32・向きは 1 バイト、地面・強制の印、補う tick 数）。
    /// 何も変わっていなければ None。送ったものを覚える。
    fn delta_packet(&mut self, now: u64) -> Option<Vec<u8>> {
        let pos = [0, 1, 2].map(|i| (self.pos[i] - self.sent_pos[i]).abs() > 1e-4);
        let rot = [byte_angle(self.pitch), byte_angle(self.yaw), byte_angle(self.head_yaw)];
        let rch = [rot[0] != self.sent_rot[0], rot[1] != self.sent_rot[1], rot[2] != self.sent_head];
        if !pos.iter().any(|&b| b) && !rch.iter().any(|&b| b) && self.on_ground == self.sent_ground {
            return None;
        }
        // 補う tick 数: 位置が変わった時は前に送ってからの tick（ふつう 1）、向きだけなら 0（BDS と同じ）
        let ticks = if pos.iter().any(|&b| b) { now.saturating_sub(self.sent_at).clamp(1, 20) } else { 0 };
        let p = packet(111, |w| {
            w.varu64(self.rid);
            for i in 0..3 {
                w.bool(pos[i]);
                if pos[i] {
                    w.f32(self.pos[i]);
                }
            }
            for i in 0..3 {
                w.bool(rch[i]);
                if rch[i] {
                    w.u8(rot[i]);
                }
            }
            w.bool(self.on_ground).bool(false).bool(false).bool(false).varu64(ticks);
        });
        for i in 0..3 {
            if pos[i] {
                self.sent_pos[i] = self.pos[i];
            }
        }
        self.sent_rot = [rot[0], rot[1]];
        self.sent_head = rot[2];
        self.sent_ground = self.on_ground;
        self.sent_at = now;
        Some(p)
    }
}

/// LevelSoundEvent（モブの声。entity は minecraft:zombie などで、クライアントがその声を選ぶ）
pub fn mob_sound(name: &str, pos: [f32; 3], entity: &str) -> Vec<u8> {
    mob_sound_x(name, pos, -1, entity)
}

/// extra つき（fall はぶつかったブロックの番号）
pub fn mob_sound_x(name: &str, pos: [f32; 3], extra: i32, entity: &str) -> Vec<u8> {
    sound_packet(name, pos, extra, entity, false, -1)
}

/// uid は鳴らしたエンティティの番号（-1 = なし）。BDS 1.26.70.3 は、種類を書いた音にはいつも番号も書く（12/24 bp/KaroSn1 ほかの記録
/// 2,700 件ほどで例外なし）。クライアントはこの番号のモブを見て、子の声や声の種類（sounds.json の variants。豚・ネコ・馬・硫黄キューブ
/// など 10 種）を選ぶ。12/25 までの KDS はいつも -1 で、大人のふつうの声しか選べなかった
fn sound_packet(name: &str, pos: [f32; 3], extra: i32, entity: &str, baby: bool, uid: i64) -> Vec<u8> {
    packet(123, |w| {
        w.string(name).vec3(pos).vari32(extra).string(entity).bool(baby).bool(false).i64(uid).bool(false);
    })
}

/// そのモブが出した音（場所は呼ぶ側が決める）
pub fn said(m: &Mob, name: &str, pos: [f32; 3]) -> Vec<u8> {
    sound_packet(name, pos, -1, &m.def().id, m.is_baby(), m.rid as i64)
}

/// そのモブの声（目の高さ・種類・子供の印つき。子供の印があると、クライアントが高い声で鳴らす。BDS 1.26.70.3 12/23・par/OpVa〜Vc）
pub fn voice(m: &Mob, name: &str) -> Vec<u8> {
    said(m, name, m.eye())
}

/// 高い所から落ちて着いた: 土ぼこり（ActorEvent 38）と音。音の高さは、着く前の tick の位置（y）。傷が 4 を超えると fall.big で、続けて着いた
/// ブロックの音（fall）。ブリーズは傷つかず、land だけ（BDS 1.26.70.3 12/24 bp/KaroSn1・KaroFl1・KaroWv1: クモ・洞窟グモ・カエル・牛・ゾンビ村人と、
/// 着く前の tick までに 3 を超えて落ちたブリーズの 10 回。3 以下の 11 回は何も出ない）。前は、人とカエルのほかは、落ちても傷の声だけだった。
/// 傷を受けない種類は土ぼこりだけ（bp/KaroTrap1・KaroCs4: マグマキューブ 24 回・ガスト 1 回。3.19 から落ちたスケルトンなど 50 体は何も出ない）
fn land_noise(m: &Mob, below: u32, big: bool, hurt: bool, y: f32, out: &mut Outbox) {
    send_to(out, &m.viewers, &pk::actor_event(m.rid, 38, 0));
    let at = [m.pos[0], y, m.pos[2]];
    if m.def().special == newmob::Special::Breeze {
        send_to(out, &m.viewers, &said(m, "land", at));
        return;
    }
    if !hurt {
        return;
    }
    send_to(out, &m.viewers, &said(m, if big { "fall.big" } else { "fall.small" }, at));
    send_to(out, &m.viewers, &sound_packet("fall", at, below as i32, &m.def().id, m.is_baby(), m.rid as i64));
}

/// 見えている人へ（コマンドから持ち物を変えたときなど）
pub fn send_to_viewers(m: &Mob, out: &mut Outbox, p: &[u8]) {
    send_to(out, &m.viewers, p);
}

fn send_to(out: &mut Outbox, viewers: &HashSet<ConnId>, p: &[u8]) {
    for &v in viewers {
        out.push(v, p);
    }
}

// ---- 本体の入れ替え ----

/// 空中にあって、チャンクの記録にもブロックにも無い物を、次の本体へ渡す形（Entities::handoff_save）:
/// 落ちている途中のブロック・火のついた TNT・飛んでいるエンダーパール
pub fn in_flight(m: &Mobs) -> Vec<Compound> {
    [falling::to_nbt(m), tnt::to_nbt(m), thrown::to_nbt(m)].concat()
}

/// in_flight で渡した物を、続きから動かす（今の次元で）
pub fn resume_in_flight(m: &mut Mobs, shared: &Shared, c: &Compound) -> bool {
    match c.str("Kind") {
        Some("falling") => falling::resume(m, shared, c),
        Some("tnt") => tnt::resume(m, shared, c),
        Some("pearl") => thrown::resume(m, shared, c),
        _ => false,
    }
}

/// 渡す物の共通の所
fn in_flight_nbt(kind: &str, dim: i32, pos: [f32; 3], vel: [f32; 3]) -> Compound {
    let mut c = Compound::new();
    c.insert("Kind", Value::String(kind.into()));
    c.insert("Pos", f3(pos));
    c.insert("Motion", f3(vel));
    c.insert("DimensionId", Value::Int(dim));
    c
}

/// 引き継いだ物を、まだ見せていない近くの人（seen に足して返す）。前の本体の姿は入れ替えのとき消してある
fn newcomers(sessions: &HashMap<ConnId, Session>, seen: &mut HashSet<ConnId>, dim: i32, pos: [f32; 3]) -> Vec<ConnId> {
    let (cx, cz) = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
    let new: Vec<ConnId> = sessions.iter().filter(|(i, o)| o.state == State::InGame && !seen.contains(*i) && o.wants_chunk_in(dim, cx, cz)).map(|(&i, _)| i).collect();
    seen.extend(new.iter().copied());
    new
}

// ---- 作る・消す ----

/// バニラで minecraft:despawn を持たない生き物（BDS 1.26.66 の vanilla パックの entities を版ごとに重ねて調べた。12/8）。
/// 遠くても消えないし、手放すときは書いて残す。
const NO_DESPAWN: &[&str] = &[
    "minecraft:allay", "minecraft:bee", "minecraft:breeze", "minecraft:copper_golem", "minecraft:elder_guardian", "minecraft:ender_dragon",
    "minecraft:iron_golem", "minecraft:npc", "minecraft:shulker", "minecraft:sniffer", "minecraft:snow_golem", "minecraft:villager",
    "minecraft:villager_v2", "minecraft:warden", "minecraft:wither", "minecraft:armor_stand", "minecraft:agent",
];
/// これより遠いとすぐ消える距離（minecraft:despawn の despawn_from_distance の max_distance。既定 128。魚・オウムガイは 40、
/// ブルート・ゾグリンは 54。BDS 1.26.70 の entities）
fn despawn_max(d: &MobDef) -> f32 {
    if d.custom.is_some() {
        return 128.0;
    }
    match d.id.strip_prefix("minecraft:").unwrap_or("") {
        "cod" | "salmon" | "pufferfish" | "tropicalfish" | "nautilus" | "zombie_nautilus" => 40.0,
        "piglin_brute" | "zoglin" => 54.0,
        _ => 128.0,
    }
}

/// これより遠いとすぐ消える距離。server.properties の tick-distance（シミュレーション距離）で決まり、4 では 44、6 以上は 128
/// （minecraft.wiki Mob_spawning の Bedrock の Despawning: "On simulation distance 4, mobs immediately despawn when they are more than 44 blocks
/// from the nearest player."・"On simulation distances 6 and higher, … (2) more than 128 blocks from the nearest player."・
/// "Fish despawn at a shorter distance, when they are more than 40 blocks from the nearest player on all simulation distances."）。
/// BDS 1.26.70.3 で測った 12/24（距離 4）: 自然に湧いた敵は、いなくなった 18 体のうち 16 体が最後に見た距離 43.6〜43.9。人を 22 マス動かすと、
/// 44 マスより遠くなった敵が次の tick で全部消えた。前は 128 マスだったので、湧かない所（44 より遠く）に敵がたまって上限をふさいでいた。
/// 44 は自然に湧いた物だけ。keep（独自モブ・ボス・名札つき・人が乗っている）は前のまま。
/// スクリプト・summon・スポーンエッグで出した物、テイムした物などは persistent なので、ここへ来ない
fn despawn_far(d: &MobDef, tick_dist: i32, keep: bool) -> f32 {
    let max = despawn_max(d);
    // 種類ごとに決まった距離（魚 40・ブルートとゾグリン 54）は、シミュレーション距離では縮まない
    if keep || d.custom.is_some() || max < 128.0 { max } else { nether_spawn::reach_of(tick_dist) }
}

/// 距離では消えない（自分の決まりで去る）。行商人は、帰る時（more.rs の trader_tick）か取引の在庫が無い時だけ、24 マスより遠いと消える
/// （BDS 1.26.70 の wandering_trader.json の minecraft:despawn の filters。1.26.70.3 でも 60 マス離れて 2000 tick 消えなかった 12/24）。
/// ヴィンディケーターとエヴォーカーは、襲撃の組（raid_despawn）でしか minecraft:despawn を持たない
fn stays_far(d: &MobDef) -> bool {
    d.custom.is_none() && matches!(d.id.as_str(), "minecraft:wandering_trader" | "minecraft:vindicator" | "minecraft:evocation_illager")
}

/// 自然に湧いたモブが、いま消えるか（20 tick に 1 回呼ぶ）: despawn_far より遠いとすぐ、32 マスより遠くに 30 秒いると 1 tick に 1/800。
/// 30 秒は、32 マス以内に人が来るか傷を受けると数え直す（BDS の minecraft:despawn の min_range_inactivity_timer 30・
/// min_range_random_chance 800。minecraft.wiki Mob_spawning の Bedrock: "1 in 800 chance to despawn on each game tick" は
/// "if they have not taken damage for 30 seconds"）。
fn fades(mob: &mut Mob, players: &[PlayerView], tick_dist: i32, now: u64, rng: &mut Rng) -> bool {
    if mob.boss || mob.hang.is_some() || stays_far(mob.def()) {
        return false;
    }
    let near2 = players.iter().map(|p| (0..3).map(|i| (p.feet[i] - mob.pos[i]).powi(2)).sum::<f32>()).fold(f32::MAX, f32::min);
    let keep = mob.name.is_some() || mob.rider.is_some();
    if near2 > despawn_far(mob.def(), tick_dist, keep).powi(2) {
        return true;
    }
    if near2 <= 32.0 * 32.0 || mob.far_since == 0 {
        mob.far_since = now.max(1);
    }
    now >= mob.far_since + 600 && rng.next() % 40 == 0
}

fn no_despawn(d: &MobDef) -> bool {
    d.custom.is_none() && NO_DESPAWN.contains(&d.id.as_str())
}

impl Mobs {
    /// 糸を踏む、モブと落とし物のほかの物（番号・箱の底の真ん中・次の tick に消えうる物の動き・幅）。redstone の trips
    pub(crate) fn wire_steppers(&self, d: i32) -> Vec<(u64, [f32; 3], [f32; 3], f32)> {
        let z = [0.0f32; 3];
        let mut v = vec![];
        v.extend(self.arrows.values().filter(|a| a.dim == d).map(|a| (a.rid, a.pos, if a.stuck { z } else { a.vel }, 0.25)));
        v.extend(self.thrown.values().filter(|a| a.dim == d).map(|a| (a.rid, a.pos, a.vel, 0.25)));
        v.extend(self.rockets.values().filter(|a| a.dim == d).map(|a| (a.rid, a.pos, z, 0.25)));
        v.extend(self.tnt.values().filter(|a| a.dim == d).map(|a| (a.rid, a.pos, z, 0.98)));
        v.extend(self.falling.values().filter(|a| a.dim == d).map(|a| (a.rid, a.pos, a.vel, 0.98)));
        v
    }
}

impl Mobs {
    /// 全体の上限 200（Bedrock の global mob cap）に当たっているか。数えるのは湧き方の表（spawn_rules）のある種類だけ
    /// （minecraft.wiki Mob_spawning の Bedrock: "Only mobs that have spawn rules count toward the global cap (i.e. armor stands and minecarts
    /// do not take up cap space)"）。前は防具立て・村人・乗り物も数えていて、多い所のそばに人がいると、鯖じゅうの自然湧きが止まった
    pub(super) fn spawn_full(&self) -> bool {
        const CAP: usize = 200;
        self.list.len() >= CAP && {
            let t = tables();
            self.list.values().filter(|mb| mb.dead.is_none() && t.spawn.contains_key(&mb.def().id)).count() >= CAP
        }
    }

    /// その次元の地形の写し（0 は terrain、ネザー・エンドは terrain_x）。
    pub fn terrain_in(&mut self, dim: i32) -> &mut Terrain {
        if dim == 0 { &mut self.terrain } else { &mut self.terrain_x[crate::game::dim::idx(dim).max(1) - 1] }
    }

    pub fn has(&self, rid: u64) -> bool {
        self.list.contains_key(&rid)
    }

    /// モブを出す（見えるプレイヤーには次の見える範囲の処理で AddActor を送る）。
    pub fn spawn(&mut self, shared: &Shared, def: usize, pos: [f32; 3], yaw: f32, persistent: bool) -> u64 {
        self.spawn_ex(shared, def, pos, yaw, persistent, Some("minecraft:entity_spawned"))
    }

    /// 出す（独自モブは event を起こす。読み込みは None で、あとから custom::load）。
    pub fn spawn_ex(&mut self, shared: &Shared, def: usize, pos: [f32; 3], yaw: f32, persistent: bool, event: Option<&str>) -> u64 {
        let rid = match self.reuse_rid.take() {
            // JS の数（f64）で正確に表せて、いま使われていない番号だけ
            Some(u) if u > 0 && u < (1 << 53) && !self.list.contains_key(&u) => {
                shared.bump_entity_id(u);
                u
            }
            _ => {
                // 投げる型かどうかは番号で決まる。出来事が型を決めているときは、その型の番号が出るまで進める（番号は増えるだけなので、とばしてよい）
                let mut rid = shared.next_entity_id();
                let id = tables().defs[def].id.as_str();
                if let Some(want) = ai::wants_throw(id, event) {
                    let throws = |r: u64| match id {
                        "minecraft:drowned" => ai::drowned_ranged_rid(r),
                        "minecraft:piglin" => !ai::piglin_melee_rid(r),
                        _ => ai::frostbite_ranged_rid(r),
                    };
                    for _ in 0..500 {
                        if throws(rid) == want {
                            break;
                        }
                        rid = shared.next_entity_id();
                    }
                }
                rid
            }
        };
        let d: &'static MobDef = &tables().defs[def];
        let mut ai = Ai { fuse: -1, ..Default::default() };
        if let Some((_, lo, hi)) = d.lays {
            ai.egg_in = self.rng.range(lo, hi) * if newmob::fast() { 1 } else { 20 } / if newmob::fast() { 3 } else { 1 };
        }
        // 装備の表は湧いたときだけ振る（読み込み・変身は event が None。gear.rs が保存から読む）
        let mut rolled = vec![];
        if let (Some(t), Some(_)) = (&d.equipment, event) {
            // ドラウンドの投げる型（6.25%。ai.rs の drowned_ranged_rid）は、行動パックの ranged_equipment の表 drowned_ranged_equipment.json
            // （トライデント 1 本 + 8% で オウムガイの殻）を振る。前は近接の表（釣り竿 3.75%・殻 8%）だけで、トライデントのドラウンドは
            // 1 体も湧かなかった（12/20 運営「トライデントを持ったドラウンドがスポーンしない」）。ゾンビの変身（event なし）・拾った物は別
            let ranged_drowned = d.id == "minecraft:drowned" && event.is_some_and(|e| e.ends_with("entity_spawned") || ai::wants_throw(&d.id, event) == Some(true)) && ai::drowned_ranged_rid(rid);
            let t = if ranged_drowned { "loot_tables/entities/drowned_ranged_equipment.json" } else { t.as_str() };
            let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
            rolled = tables().roll(t, &ctx, &shared.tables, &mut self.rng);
        }
        // フロストバイトの投げる型（ai.rs の frostbite_ranged。4 体に 1 体）は氷の玉を手に持って出る（frostbite.json の ranged_equipment:
        // frostbite_ranged_equipment.json は氷の玉 1 つ。投げる型は「手に氷の玉」が条件。バニラの定義から。BDS では未確認）
        if d.id == "minecraft:frostbite" && event.is_some() && ai::frostbite_ranged_rid(rid) {
            if let Some(i) = shared.tables.by_name("minecraft:ice_ball") {
                rolled.push(Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
            }
        }
        // ピグリンは半分が金の剣で近くを殴る（minecraft.wiki Piglin: 金の剣 45%・金の槍 5%・クロスボウ 50%。槍は剣にまとめた。
        // 表は piglin_gear_ranged（クロスボウ）だけで、KDS のピグリンは全員がクロスボウを撃っていた。12/17 運営「装填速度が速すぎる」）
        if d.id == "minecraft:piglin" && event.is_some() && ai::piglin_melee_rid(rid) {
            if let (Some(x), Some(s)) = (shared.tables.by_name("minecraft:crossbow"), shared.tables.by_name("minecraft:golden_sword")) {
                let (xid, sid) = (x.id, s.id);
                for st in rolled.iter_mut().filter(|st| st.id == xid) {
                    *st = Stack { id: sid, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                }
            }
        }
        let equipment = None;
        // 村人は出来事で職業を決める（/summon は職業つき・村で湧くのは無職。villager.rs）
        let variant = villager::initial_variant(d, event, &mut self.rng);
        let jump_strength = ride::initial_jump_strength(d, &mut self.rng);
        let strength = ride::initial_strength(d, &mut self.rng);
        // 見た目: 定義の決まった値（ハスク 2・シュルカー 16…）と、湧いたときに乱数で決まる値（馬の色と模様・熱帯魚・ラマ）
        let vanilla = d.custom.is_none();
        // 湧いたときの子供（定義の確率。飼う動物・ゾンビの仲間・村人・新しいモブはそれぞれの所で決める）
        let baby0 = match (&d.baby, event) {
            (Some(b), Some(ev)) if ev.ends_with("entity_spawned") && baby_rate(d) > 0.0 && self.rng.f32() < baby_rate(d) => baby_time(d, b),
            // /summon … minecraft:entity_born は子供（BDS 1.26.70.3 で 45 種を確かめた 12/22）
            // /summon hoglin ~ ~ ~ 0 0 spawn_baby は子（BDS 1.26.70.3 12/23。前は大人が出た）
            (Some(b), Some(ev)) if d.id == "minecraft:hoglin" && ev.trim_start_matches("minecraft:") == "spawn_baby" => baby_time(d, b),
            (Some(b), Some(ev)) if ev.ends_with(":entity_born") && d.custom.is_none() && d.id != "minecraft:sulfur_cube" => baby_time(d, b),
            _ => 0,
        };
        // 湧いたときに子供になった村人は無職（職業の組は大人だけ。villager_v2.json の entity_spawned）
        let variant = if baby0 > 0 && !d.professions.is_empty() && event.is_some_and(|e| e.ends_with("entity_spawned")) { villager::UNEMPLOYED } else { variant };
        let mut variant = if variant == 0 && vanilla { d.variant } else { variant };
        let (mut mark0, mut color0, mut color2) = (if vanilla { d.mark_variant } else { 0 }, d.color.unwrap_or(0), 0);
        if event.is_some_and(|e| e.ends_with("entity_spawned")) {
            for set in &d.spawn_random {
                let total: f32 = set.iter().map(|o| o.w.max(0.0)).sum();
                let mut r = self.rng.f32() * total;
                for o in set {
                    r -= o.w.max(0.0);
                    if r < 0.0 {
                        variant = o.variant.unwrap_or(variant);
                        mark0 = o.mark.unwrap_or(mark0);
                        color0 = o.color.unwrap_or(color0);
                        color2 = o.color2.unwrap_or(color2);
                        break;
                    }
                }
            }
        }
        // サケは 3 つの大きさ（salmon.json の entity_spawned: 小 0.5 が 30・中 1 が 50・大 1.5 が 15）
        let size_k = if d.id == "minecraft:salmon" && event.is_some_and(|e| e.ends_with("entity_spawned")) {
            match self.rng.range(0, 94) {
                0..=29 => 0.5,
                30..=79 => 1.0,
                _ => 1.5,
            }
        } else {
            1.0
        };
        // 村人の肌は 6 種から（BDS 1.26.70.3 の AddActor の 104 も 0〜5。前は全員 0 の同じ肌だった）
        let skin = if matches!(d.id.as_str(), "minecraft:villager_v2" | "minecraft:zombie_villager_v2") { self.rng.range(0, 5) } else { 0 };
        // 近くで殴るピグリンは variant 1・クロスボウは 0（piglin.json の melee_unit・ranged_unit）
        if d.id == "minecraft:piglin" && event.is_some() && baby0 == 0 && ai::piglin_melee_rid(rid) {
            variant = 1;
        }
        let max_health = match d.health_range {
            Some((lo, hi)) if hi >= lo => lo + self.rng.below((hi - lo) as i32 + 1) as f32,
            _ => 0.0,
        };
        let m = Mob {
            rid,
            def,
            pos,
            vel: [0.0; 3],
            slip: 0.0,
            yaw,
            pitch: 0.0,
            head_yaw: yaw,
            health: if max_health > 0.0 { max_health } else { d.init_health },
            max_health,
            on_ground: false,
            fire_ticks: 0,
            env: Default::default(),
            size_k,
            skin,
            age: 0,
            persistent: persistent || no_despawn(d),
            far_since: 0,
            cave: false,
            name: None,
            sheared: false,
            color: color0,
            equipment,
            ai,
            immune_until: 0,
            last_damage: 0.0,
            last_player_hit: None,
            last_mob_hit: None,
            last_fireball: 0,
            charged: event.is_some_and(|e| e.ends_with("become_charged") || e.ends_with("charged_creeper")) && d.id == "minecraft:creeper",
            head_drop: false,
            mount_kind: "",
            fall: 0.0,
            dead: None,
            viewers: HashSet::new(),
            sent_pos: pos,
            sent_rot: [0, 0],
            sent_head: 0,
            sent_ground: false,
            sent_at: 0,
            near2: 0.0,
            meta_dirty: false,
            npc: None,
            effects: Default::default(),
            infest: 0,
            sent_flags: 0,
            sent_aim: None,
            stats: d,
            groups: vec![],
            props: d.custom.and_then(custom::entity).map(|e| e.default_props()).unwrap_or_default(),
            prop_over: None,
            pending: vec![],
            timer_at: None,
            bpx: None,
            dim: crate::game::dim::current(),
            baby_ticks: baby0,
            love: 0,
            breed_cd: 0,
            mate_t: 0,
            love_cause: None,
            parent: None,
            saddled: false,
            tamed: false,
            owner: None,
            temper: 0,
            buck_at: 0,
            rider: None,
            rider_seen: [0.0; 3],
            driven_at: 0,
            item_boost: (0, 1.0),
            rail: false,
            cart_push: [0.0; 2],
            variant,
            trade: None,
            leash: None,
            leash_prev: [0.0; 3],
            boss: false,
            beam: None,
            no_base: false,
            mount: None,
            src_uid: 0,
            link_wait: Vec::new(),
            mount_sent: HashSet::new(),
            stand: (d.brain == Brain::Stand).then(Default::default),
            gear: None,
            passengers: Vec::new(),
            mob_riders: 0,
            link_roster: 0,
            inv: None,
            chested: false,
            jump_strength,
            strength,
            move_speed: d.speed_range.map(|(lo, hi)| lo + self.rng.f32() * (hi - lo)),
            jump_hold: 0,
            job_site: None,
            cure: [0, 0],
            convert_at: 0,
            decor: None,
            bds_extra: None,
            body_pts: 0.0,
            cart_lock: false,
            act_rail: false,
            hop_next: 0,
            nudged: false,
            vl: (!d.professions.is_empty()).then(Default::default),
            raid_id: 0,
            captain: false,
            carried: None,
            door_break: 0,
            player_made: false,
            mark: mark0,
            color2,
            hang: None,
            knot: None,
            knot_wait: None,
            cmd_killed: false,
            no_drop: false,
            xp_due: 0,
            loot_due: vec![],
            head_wet: false,
            first_sounds: Vec::new(),
        };
        self.list.insert(rid, m);
        if let Some(ev) = event {
            let b = door_break::on_spawn(&d.id, ev, &mut self.rng);
            self.list.get_mut(&rid).unwrap().door_break = b;
            goat::born(self.list.get_mut(&rid).unwrap(), ev, &mut self.rng);
        }
        // 手の物・防具（gear.rs）。地域の難しさは defs.rs の regional（難易度で決まる）
        if !rolled.is_empty() || d.gear.as_ref().is_some_and(|g| g.pickup.is_some()) && event.is_some() {
            let m = self.list.get_mut(&rid).unwrap();
            gear::on_spawn(m, rolled, &shared.tables, &mut self.rng, defs::regional(shared.body.difficulty()));
        }
        // 村人の種類は湧いた所のバイオーム（読み込みは保存の MarkVariant）
        if event.is_some() && villager::has_mark(d) {
            let p = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
            let mark = spawn::biome_tags_at(shared, p).map(villager::mark_of_biome).unwrap_or(0);
            self.list.get_mut(&rid).unwrap().mark = mark;
        }
        // 羊の毛の色も、湧いた所のバイオームで決まる（life.rs）
        if d.id == "minecraft:sheep" && d.custom.is_none() && event.is_some_and(|e| e.ends_with("entity_spawned")) {
            let p = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
            let colour = life::sheep_colour(spawn::biome_tags_at(shared, p).unwrap_or(&[]), self.rng.f32());
            self.list.get_mut(&rid).unwrap().color = colour;
        }
        // スライム・マグマキューブの大きさ（slime.rs。読み込みは保存の Variant で load_chunk が付け替える）
        if slime::is_slime_id(&d.id) {
            if let Some(size) = slime::initial_size(event, &mut self.rng) {
                let m = self.list.get_mut(&rid).unwrap();
                m.variant = size;
                slime::apply(m, true);
            }
        }
        // ゾンビの仲間の子供（5%。more.rs）
        if event.is_some_and(|ev| more::zombie_baby_on_spawn(&d.id, ev, &mut self.rng)) {
            // 子供の 15% はジョッキー（近くのモブへ乗りに行く。jockey.rs）
            let jockey = event.is_some_and(|ev| jockey::on_spawn(&d.id, ev, &mut self.rng));
            let m = self.list.get_mut(&rid).unwrap();
            m.baby_ticks = i32::MAX / 2;
            m.ai.jockey = jockey as u8;
            m.meta_dirty = true;
        }
        if d.special != newmob::Special::None {
            let m = self.list.get_mut(&rid).unwrap();
            newmob::init(m, shared, event, &mut self.rng);
        } else {
            let m = self.list.get_mut(&rid).unwrap();
            farm::init(m, shared, event, &mut self.rng);
        }
        if d.id == npc::ID {
            let m = self.list.get_mut(&rid).unwrap();
            if m.name.is_none() {
                m.name = Some("NPC".into());
            }
            if m.npc.is_none() {
                m.npc = Some(Box::new(npc::Npc { raw_name: m.name.clone().unwrap_or_default(), ..Default::default() }));
            }
        }
        // クッション（置く・/summon・読み直し。hanging.rs）。/summon は白（BDS 1.26.70.3: Variant 15）
        if d.id == hanging::CUSHION {
            let m = self.list.get_mut(&rid).unwrap();
            m.hang = Some(Box::new(hanging::Hang::Cushion { killed: false }));
            m.variant = 15;
        }
        // 首ひもの結び目（/summon も）: 柵の真ん中に置き、結び目の番号を付ける（hanging.rs）
        if d.id == "minecraft:leash_knot" {
            let key = hanging::new_key(&mut self.rng);
            let m = self.list.get_mut(&rid).unwrap();
            m.pos = [pos[0].floor() + 0.5, pos[1].floor(), pos[2].floor() + 0.5];
            m.hang = Some(Box::new(hanging::Hang::Knot { key }));
            self.knot_keys.insert(key, rid);
        }
        if d.custom.is_some() {
            let m = self.list.get_mut(&rid).unwrap();
            custom::refresh(m, &mut self.rng);
            if let Some(ev) = event {
                custom::fire_w(m, ev, &mut self.rng, &mut custom::Wd::sh(shared));
            }
        }
        // スクリプトの entitySpawn・entityLoad（読み込みは event が None）
        if crate::script::active() {
            if let Some(m) = self.list.get(&rid) {
                crate::script::events::mob_spawned(m, event.is_none());
            }
        }
        // 乗り手を連れて出るモブ・罠の骨の馬（jockey.rs）
        if let Some(ev) = event.filter(|_| d.custom.is_none()) {
            jockey::riders(self, shared, rid, ev);
        }
        rid
    }

    /// 本当に消す（死んだ・remove()・自然消滅・変身など。もう戻らない）。動的プロパティも捨てる
    pub fn remove(&mut self, shared: &Shared, rid: u64, out: &mut Outbox) {
        self.stow(shared, rid, out);
        crate::script::events::owner_gone(rid);
    }

    /// 手放す（チャンクの記録・巣箱・バケツに書いてあり、あとで戻る）。見ている人からは消えるが、動的プロパティは残す
    pub fn stow(&mut self, shared: &Shared, rid: u64, out: &mut Outbox) {
        // スクリプトの entityRemove（before・after）
        if crate::script::active() {
            if let Some(m) = self.list.get(&rid) {
                crate::script::events::mob_removing(m);
            }
        }
        if let Some(mut m) = self.list.remove(&rid) {
            if m.src_uid != 0 && self.uid_rid.get(&m.src_uid) == Some(&rid) {
                self.uid_rid.remove(&m.src_uid);
            }
            wither::gone(&mut m, out);
            send_to(out, &m.viewers, &pk::remove_actor(rid as i64));
            shared.ws.entity_tags.lock().unwrap().remove(&rid);
        }
    }
}

// ---- 保存（チャンクの 0x32 記録） ----

/// チャンクの記録に書くモブか。transient（行動パック）のモブは保存しない（BDS の fishing_hook と同じ）
fn savable(m: &Mob) -> bool {
    m.dead.is_none() && m.persistent && !m.def().bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::TRANSIENT != 0)
}

/// この乗り物に乗っているモブ（乗った順）
fn riders_of<'a>(list: impl Iterator<Item = &'a Mob>, vehicle: u64) -> Vec<u64> {
    let mut v: Vec<(u64, u64)> = list.filter(|x| x.mount == Some(vehicle) && x.dead.is_none() && x.persistent).map(|x| (x.ai.ride_order, x.rid)).collect();
    v.sort_unstable();
    v.into_iter().map(|x| x.1).collect()
}

fn f3(v: [f32; 3]) -> Value {
    Value::List(5, v.iter().map(|&x| Value::Float(x)).collect())
}

/// ハーネスを付けたハッピーガストの印（FlagsTwo の 58・59・61）
const GHAST_DRIVE: i64 = (1 << 58) | (1 << 59) | (1 << 61);

fn mob_nbt(m: &Mob, tags: &[String], shared: Option<&Shared>, knots: &HashMap<u64, i64>, riders: &[u64]) -> Compound {
    if let Some(h) = m.hang.as_deref() {
        return hanging::save(m, h, tags);
    }
    let d = m.def();
    let mut c = Compound::default();
    c.insert("identifier", Value::String(d.id.clone()));
    c.insert("UniqueID", Value::Long(m.rid as i64));
    c.insert("Pos", f3(m.pos));
    c.insert("Rotation", Value::List(5, vec![Value::Float(m.yaw), Value::Float(m.pitch)]));
    c.insert("Motion", f3([0.0; 3]));
    c.insert("OnGround", Value::Byte(m.on_ground as i8));
    c.insert("Fire", Value::Short(m.fire_ticks.clamp(0, i16::MAX as i32) as i16));
    if let Some(fx) = m.effects.to_nbt() {
        c.insert("ActiveEffects", fx);
    }
    c.insert("Persistent", Value::Byte(1));
    c.insert("Sheared", Value::Byte(m.sheared as i8));
    if d.id == crystal::ID {
        c.insert("ShowBottom", Value::Byte(!m.no_base as i8));
    }
    if m.charged {
        c.insert("KaroCharged", Value::Byte(1));
    }
    c.insert("Color", Value::Byte(m.color as i8));
    c.insert("definitions", Value::List(8, vec![Value::String(format!("+{}", d.id))]));
    if m.skin != 0 {
        c.insert("SkinID", Value::Int(m.skin));
    }
    if d.id == "minecraft:hopper_minecart" {
        // 止めた状態は、開き直しても残る（BDS は component group で持つ。前に読んだ記録の組より、今の状態が先）
        c.insert("definitions", Value::List(8, vec![Value::String(format!("+{}", d.id)), Value::String(if m.cart_lock { "+minecraft:hopper_inactive" } else { "+minecraft:hopper_active" }.into())]));
    }
    if m.size_k != 1.0 {
        let g = if m.size_k < 1.0 { "+minecraft:scale_small" } else { "+minecraft:scale_large" };
        c.insert("definitions", Value::List(8, vec![Value::String(format!("+{}", d.id)), Value::String("+minecraft:adult".into()), Value::String(g.into())]));
    }
    custom::save(m, &mut c);
    newmob::save(m, &mut c);
    horse_trap::save(m, &mut c);
    // 子供・恋・鞍・飼い慣らし・種類・取引（BDS と同じ名前）
    c.insert("IsBaby", Value::Byte(m.is_baby() as i8));
    if m.is_baby() {
        c.insert("Age", Value::Int(-m.baby_ticks));
    }
    if m.love > 0 {
        c.insert("InLove", Value::Int(m.love));
    }
    if m.breed_cd > 0 {
        c.insert("BreedCooldown", Value::Int(m.breed_cd));
    }
    c.insert("Saddled", Value::Byte(m.saddled as i8));
    c.insert("IsTamed", Value::Byte(m.tamed as i8));
    if let Some(o) = m.owner {
        c.insert("OwnerNew", Value::Long(o));
    }
    // 乗っているモブ（BDS と同じ: 乗り物の LinksTag に乗り手の UniqueID。乗り手の記録には何も書かない）
    if !riders.is_empty() {
        let l = riders.iter().enumerate().map(|(i, &r)| {
            let mut e = Compound::default();
            e.insert("entityID", Value::Long(r as i64));
            e.insert("linkID", Value::Int(i as i32));
            Value::Compound(e)
        });
        c.insert("LinksTag", Value::List(10, l.collect()));
    }
    // 結び目につないでいる（BDS と同じ LeasherID = 結び目の UniqueID）
    if let Some(k) = m.knot.and_then(|k| knots.get(&k).copied()).or(m.knot_wait) {
        c.insert("LeasherID", Value::Long(k));
    }
    if m.temper > 0 {
        c.insert("Temper", Value::Int(m.temper));
    }
    c.insert("Variant", Value::Int(m.variant));
    if m.mark != 0 {
        c.insert("MarkVariant", Value::Int(m.mark));
    }
    if m.color2 != 0 {
        c.insert("Color2", Value::Byte(m.color2 as i8));
    }
    if let Some(sh) = shared {
        armor_stand::save(m, &mut c, &sh.tables, &sh.blocks);
        gear::save(m, &mut c, &sh.tables, &sh.blocks);
        // 体の物（馬の鎧・ラマのじゅうたん・狼の鎧）: BDS 1.26 は Armor の 5 番目（体）から読む（SkipBodySlotUpgrade）。
        // karo は馬の鎧を ChestItems の 1 番・ほかを KaroDecor に持つので、Armor の 5 番目にも書く（12/8 往復で消えていた）
        if let Some(b) = ride::body_item(m) {
            let mut l = armor_stand::read_list(&c, "Armor", &sh.tables);
            l.resize(5, None);
            l[4] = Some(b);
            c.insert("Armor", armor_stand::item_list(&l, &sh.tables, &sh.blocks));
        }
    }
    if let (Some(t), Some(sh)) = (m.trade.as_ref(), shared) {
        c.insert("Offers", Value::Compound(trade::offers_save_nbt(t, &sh.tables, &sh.blocks)));
        c.insert("TradeExperience", Value::Int(t.exp));
        c.insert("TradeTier", Value::Int(t.tier()));
    }
    // 村人の仕事場・ゾンビ村人の治る残り（karo の名前。BDS は読まない）
    if let Some(j) = m.job_site {
        c.insert("KaroJobSite", Value::List(3, j.iter().map(|&x| Value::Int(x)).collect()));
    }
    // 治療の割引は BDS の欄に書く（BDS 1.26.70.3 の村人と同じ。12/13 までは KaroCured に回数を書いていた）
    if m.cure != [0, 0] {
        c.insert("LowTierCuredDiscount", Value::Int(m.cure[0]));
        c.insert("HighTierCuredDiscount", Value::Int(m.cure[1]));
    }
    vlife::save(m, &mut c);
    tame::save(m, &mut c);
    goat::save(m, &mut c);
    axolotl::save(m, &mut c);
    // 襲撃者（raid.rs）・エンダーマンの持つブロック
    if m.raid_id > 0 {
        c.insert("KaroRaid", Value::Int(m.raid_id as i32));
    }
    if m.captain {
        c.insert("KaroCaptain", Value::Byte(1));
    }
    if m.ai.x.rm.patrol {
        c.insert("KaroPatrol", Value::Byte(1));
    }
    if let Some(b) = m.carried {
        c.insert("KaroCarried", Value::Int(b as i32));
    }
    if m.door_break != 0 {
        c.insert("KaroBreakDoors", Value::Byte(m.door_break as i8));
    }
    if m.player_made {
        c.insert("KaroPlayerMade", Value::Byte(1));
    }
    if m.convert_at > 0 {
        c.insert("KaroConvertIn", Value::Int(m.convert_at.saturating_sub(m.age) as i32));
    }
    // 乗り物・馬の持ち物（BDS と同じ ChestItems・Chested）
    c.insert("Chested", Value::Byte(m.chested as i8));
    if m.strength > 0 {
        c.insert("Strength", Value::Int(m.strength as i32));
        c.insert("StrengthMax", Value::Int(5));
    }
    if let (Some(items), Some(sh)) = (m.inv.as_ref(), shared) {
        let l: Vec<Value> = items
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|s| Value::Compound(crate::game::inventory::stack_to_nbt(s, i as u8, &sh.tables, &sh.blocks))))
            .collect();
        c.insert("ChestItems", Value::List(10, l));
    }
    if let (Some(dc), Some(sh)) = (m.decor.as_ref(), shared) {
        c.insert("KaroDecor", Value::Compound(crate::game::inventory::stack_to_nbt(dc, 0, &sh.tables, &sh.blocks)));
    }
    if let Some(n) = &m.name {
        c.insert("CustomName", Value::String(n.clone()));
        c.insert("CustomNameVisible", Value::Byte(1));
    }
    // NPC（BDS 1.26.70.3 と同じ欄。InterativeText は BDS の綴り）
    if let Some(n) = m.npc.as_deref() {
        c.insert("RawtextName", Value::String(n.raw_name.clone()));
        c.insert("InterativeText", Value::String(n.interact.clone()));
        c.insert("Actions", Value::String(n.actions.clone()));
    }
    if !tags.is_empty() {
        c.insert("Tags", Value::List(8, tags.iter().map(|t| Value::String(t.clone())).collect()));
    }
    let mut hp = Compound::default();
    hp.insert("Name", Value::String("minecraft:health".into()));
    hp.insert("Base", Value::Float(m.max_hp()));
    hp.insert("Current", Value::Float(m.health));
    hp.insert("Max", Value::Float(m.max_hp()));
    let mut attrs = vec![Value::Compound(hp)];
    if m.jump_strength > 0.0 {
        let mut j = Compound::default();
        j.insert("Name", Value::String("minecraft:horse.jump_strength".into()));
        j.insert("Base", Value::Float(m.jump_strength));
        j.insert("Current", Value::Float(m.jump_strength));
        j.insert("Max", Value::Float(2.0));
        attrs.push(Value::Compound(j));
    }
    if let (Some(v), true) = (m.move_speed, d.speed_range.is_some()) {
        let mut j = Compound::default();
        j.insert("Name", Value::String("minecraft:movement".into()));
        j.insert("Base", Value::Float(v));
        j.insert("Current", Value::Float(v));
        j.insert("Max", Value::Float(f32::MAX));
        attrs.push(Value::Compound(j));
    }
    c.insert("Attributes", Value::List(10, attrs));
    merge_extra(m, &mut c);
    c
}

/// 湧いたときに子供になる割合。定義の表（baby_spawn）に無いか、KDS が 0 にしていた物は BDS 1.26.70.3 の entity_spawned の randomize から
/// （400 体ずつ出して確かめた 12/22）。行商人のラマは from_wandering_trader で出るので大人のまま
fn baby_rate(d: &MobDef) -> f32 {
    if d.custom.is_some() {
        return 0.0;
    }
    match d.id.strip_prefix("minecraft:").unwrap_or("") {
        "zombie_horse" => 0.2,
        "trader_llama" | "dolphin" => 0.1,
        "armadillo" | "bee" | "camel" | "glow_squid" | "panda" | "piglin" | "sniffer" | "squid" | "villager" | "villager_v2" | "zoglin" => 0.05,
        _ if generic_baby(d) => d.baby_spawn,
        _ => 0.0,
    }
}

/// 子供でいる tick。育たない子供（ageable の無い is_baby だけの組）はずっと
fn baby_time(d: &MobDef, b: &defs::BabyDef) -> i32 {
    if matches!(d.id.as_str(), "minecraft:piglin" | "minecraft:zoglin" | "minecraft:zombie_villager") || more::zombie_family(&d.id) { i32::MAX / 2 } else { b.duration * 20 }
}

/// 湧いたときに子供になるかを、定義の確率（baby_spawn）で決めるモブか
pub(crate) fn generic_baby(d: &MobDef) -> bool {
    // ピグリン・ゾンビ村人の子供は育たない（ageable ではない）ので、ここでは決めない
    d.custom.is_none()
        && d.baby_spawn > 0.0
        && d.special == newmob::Special::None
        && !more::zombie_family(&d.id)
        && d.professions.is_empty()
        && !matches!(d.id.as_str(), "minecraft:piglin" | "minecraft:zombie_villager")
}

/// 治療の割引を読む（BDS の LowTierCuredDiscount・HighTierCuredDiscount）。
/// 12/13 までの KDS は治した回数を KaroCured に書き、BDS の欄は読んでいなかった（BDS から持ってきた村人の割引が消えていた）。
/// 両方あるときは強いほう（各欄の小さいほう）。KaroCured は 1 回以上なら、BDS で 1 回治したときの値（-25・-20）に読み替える
/// （BDS は何度治しても割引が増えない。trade.rs の CURE_CAP）。保存では BDS の欄だけを書き、KaroCured は消える
fn cure_of(c: &Compound) -> [i32; 2] {
    let mut v = [c.int("LowTierCuredDiscount").unwrap_or(0).clamp(i32::MIN as i64, 0) as i32, c.int("HighTierCuredDiscount").unwrap_or(0).clamp(i32::MIN as i64, 0) as i32];
    if c.int("KaroCured").unwrap_or(0) > 0 {
        v[0] = v[0].min(-trade::CURE_CAP[0]);
        v[1] = v[1].min(-trade::CURE_CAP[1]);
    }
    v
}

/// karo が書く（書かないことに意味がある）欄。これ以外の読んだ欄は bds_extra に取っておく
fn karo_key(k: &str) -> bool {
    k.starts_with("Karo")
        || matches!(
            k,
            "identifier" | "UniqueID" | "Pos" | "Rotation" | "Motion" | "OnGround" | "Fire" | "ActiveEffects" | "Persistent" | "Sheared" | "Color"
                | "IsBaby" | "Age" | "InLove" | "BreedCooldown" | "Saddled" | "IsTamed" | "OwnerNew" | "LeasherID" | "LinksTag" | "Temper" | "Variant"
                | "Offers" | "TradeExperience" | "TradeTier" | "Chested" | "ChestItems" | "CustomName" | "CustomNameVisible" | "Tags"
                | "RawtextName" | "InterativeText" | "Actions" | "ShowBottom"
                | "Armor" | "Mainhand" | "Offhand" | "Pose" | "CanPickUpLoot" | "Sitting" | "properties"
                | "LowTierCuredDiscount" | "HighTierCuredDiscount"
        )
}

/// 読んだ記録から、karo が扱わない欄を取り出す。definitions は「そのときの飼い慣らし・子供・鞍・チェスト」と組で取っておき、
/// それが変わっていなければ保存で元の definitions（村人の職業・馬の模様などの component group）を使う
fn bds_extra_of(c: &Compound) -> Option<Box<Compound>> {
    let mut e = Compound::default();
    for (k, v) in &c.0 {
        if !karo_key(k) {
            e.insert(k.clone(), v.clone());
        }
    }
    if e.get("definitions").is_some() {
        e.insert("KaroBdsState", Value::Int(state_bits(c.int("IsTamed") == Some(1), c.int("IsBaby") == Some(1) || c.int("Age").is_some_and(|a| a < 0), c.int("Saddled") == Some(1), c.int("Chested") == Some(1))));
    }
    (!e.0.is_empty()).then(|| Box::new(e))
}

fn state_bits(tamed: bool, baby: bool, saddled: bool, chested: bool) -> i32 {
    tamed as i32 | (baby as i32) << 1 | (saddled as i32) << 2 | (chested as i32) << 3
}

/// 取っておいた欄を karo の記録へ戻す（karo が書いた欄が先）
fn merge_extra(m: &Mob, c: &mut Compound) {
    let Some(e) = m.bds_extra.as_deref() else { return };
    let same_state = e.int("KaroBdsState") == Some(state_bits(m.tamed, m.is_baby(), m.saddled, m.chested) as i64);
    for (k, v) in &e.0 {
        match k.as_str() {
            "definitions" => {
                // karo が「+名前」だけを書いたときに限り、状態が同じなら元のものを使う
                let plain = matches!(c.get("definitions"), Some(Value::List(_, l)) if l.len() <= 1);
                if same_state && plain {
                    c.insert("definitions", v.clone());
                }
            }
            "KaroBdsState" => {
                c.insert(k.clone(), v.clone());
            }
            "Attributes" => {
                // 元の属性（馬の速さ・跳ぶ力など）に、karo の分（体力・跳ぶ力）を上書き
                let (Some(Value::List(_, mine)), Value::List(_, orig)) = (c.get("Attributes"), v) else { continue };
                let name = |x: &Value| if let Value::Compound(a) = x { a.str("Name").map(|s| s.to_string()) } else { None };
                let have: std::collections::HashSet<String> = mine.iter().filter_map(name).collect();
                let mut l = mine.clone();
                l.extend(orig.iter().filter(|x| name(x).is_some_and(|n| !have.contains(&n))).cloned());
                // 体力: その個体の最大（馬は 15〜30 で個体ごと・飼った狼は 40）が karo の表より大きければ元の最大を使う
                let orig_hp = orig.iter().find_map(|x| match x {
                    Value::Compound(a) if a.str("Name") == Some("minecraft:health") => a.get("Base").and_then(|b| if let Value::Float(f) = b { Some(*f) } else { None }),
                    _ => None,
                });
                if let Some(max) = orig_hp {
                    for x in l.iter_mut() {
                        if let Value::Compound(a) = x {
                            let kmax = match a.get("Max") { Some(Value::Float(k)) => *k, _ => continue };
                            if a.str("Name") == Some("minecraft:health") && kmax < max {
                                // karo の中で満タン（karo の表の最大で頭打ち）なら、その個体の最大で満タンのまま
                                let cur = if m.health >= kmax { max } else { m.health.min(max) };
                                a.insert("Base", Value::Float(max));
                                a.insert("Max", Value::Float(max));
                                a.insert("DefaultMax", Value::Float(max));
                                a.insert("Current", Value::Float(cur));
                            }
                        }
                    }
                }
                c.insert("Attributes", Value::List(10, l));
            }
            _ => {
                if c.get(k).is_none() {
                    c.insert(k.clone(), v.clone());
                }
            }
        }
    }
}

fn float_list(c: &Compound, k: &str) -> Option<Vec<f32>> {
    match c.get(k) {
        Some(Value::List(_, l)) => Some(l.iter().filter_map(|v| if let Value::Float(f) = v { Some(*f) } else { None }).collect()),
        _ => None,
    }
}

impl Mobs {
    /// 保存してあった 1 体を出して、中身を戻す（チャンクの読み込み・魚入りバケツ。bucket.rs）。reuse_rid は呼ぶ側が決める。
    pub(crate) fn restore_one(&mut self, shared: &Shared, def: usize, c: &Compound, p: [f32; 3]) -> u64 {
        let rot = float_list(&c, "Rotation").unwrap_or_default();
        let rid = self.spawn_ex(shared, def, [p[0], p[1], p[2]], rot.first().copied().unwrap_or(0.0), true, None);
        // 地形生成が構造物と一緒に置いたもの（worldgen の server.rs）: まだ持ち物が無いので、湧いた時と同じ表を振る
        if c.int("KaroNew") == Some(1) {
            let d = &tables().defs[def];
            if let Some(t) = &d.equipment {
                let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
                let rolled = tables().roll(t, &ctx, &shared.tables, &mut self.rng);
                if let (false, Some(m)) = (rolled.is_empty(), self.list.get_mut(&rid)) {
                    gear::on_spawn(m, rolled, &shared.tables, &mut self.rng, defs::regional(shared.body.difficulty()));
                }
            }
        }
        self.reuse_rid = None;
        let m = self.list.get_mut(&rid).unwrap();
        m.bds_extra = bds_extra_of(&c);
        // 乗り物の LinksTag（乗り手の UniqueID）。乗り手がまだ読まれていないことがあるので ride::resolve_links が毎 tick 探す
        if let Some(u) = c.int("UniqueID") {
            m.src_uid = u;
        }
        if let Some(Value::List(_, l)) = c.get("LinksTag") {
            for e in l {
                if let Value::Compound(e) = e {
                    if let Some(u) = e.int("entityID") {
                        m.link_wait.push((u, 0));
                    }
                }
            }
        }
        if m.src_uid != 0 {
            self.uid_rid.insert(m.src_uid, rid);
        }
        custom::load(m, &c, &mut self.rng);
        newmob::load(m, &c);
        horse_trap::load(m, &c);
        armor_stand::load(m, &c, &shared.tables);
        gear::load(m, &c, &shared.tables);
        piglin::loaded(m);
        // 飲んでいる途中で止めたウィッチの薬（読み込んだあとは初めから。witch.rs）
        if m.def().id == witch::ID && m.equipment.as_ref().is_some_and(|e| shared.tables.name(e.id) == "minecraft:potion") {
            m.equipment = None;
        }
        if let Some(Value::List(_, attrs)) = c.get("Attributes") {
            for a in attrs {
                if let Value::Compound(a) = a {
                    // BDS 1.26 は満タンのとき Current を書かない（Base = その個体の最大）。12/8 まで既定の体力に戻っていた
                    let cur = |a: &Compound| match (a.get("Current"), a.get("Base")) {
                        (Some(Value::Float(h)), _) | (None, Some(Value::Float(h))) => Some(*h),
                        _ => None,
                    };
                    if a.str("Name") == Some("minecraft:health") {
                        if let Some(h) = cur(a) {
                            m.health = h.max(1.0);
                        }
                        // 個体ごとの最大（馬の仲間）: 保存した Max（無ければ Base）を範囲に収めて使う
                        if let Some((lo, hi)) = m.def().health_range {
                            let max = match (a.get("Max"), a.get("Base")) {
                                (Some(Value::Float(x)), _) | (None, Some(Value::Float(x))) => *x,
                                _ => m.max_health,
                            };
                            m.max_health = max.clamp(lo, hi);
                            m.health = m.health.min(m.max_health);
                        }
                    }
                    if a.str("Name") == Some("minecraft:horse.jump_strength") {
                        if let Some(h) = cur(a) {
                            m.jump_strength = h;
                        }
                    }
                    // 個体ごとの速さ（馬）: Base（薬などの効き目を除いた値）
                    if a.str("Name") == Some("minecraft:movement") {
                        if let (Some((lo, hi)), Some(Value::Float(b))) = (m.def().speed_range, a.get("Base")) {
                            m.move_speed = Some(b.clamp(lo, hi));
                        }
                    }
                }
            }
        }
        m.sheared = matches!(c.get("Sheared"), Some(Value::Byte(1)));
        m.no_base = matches!(c.get("ShowBottom"), Some(Value::Byte(0)));
        // BDS の記録では definitions に +minecraft:charged_creeper が付く
        m.charged = matches!(c.get("KaroCharged"), Some(Value::Byte(1)))
            || matches!(c.get("definitions"), Some(Value::List(_, l)) if l.iter().any(|x| matches!(x, Value::String(s) if s == "+minecraft:charged_creeper")));
        if let Some(Value::Byte(col)) = c.get("Color") {
            m.color = *col as i32;
        }
        m.name = c.str("CustomName").map(String::from);
        if m.def().id == npc::ID {
            let raw = c.str("RawtextName").map(String::from).or_else(|| m.name.clone()).unwrap_or_default();
            m.npc = Some(Box::new(npc::Npc {
                raw_name: raw,
                interact: c.str("InterativeText").unwrap_or("").to_string(),
                actions: c.str("Actions").unwrap_or("").to_string(),
            }));
        }
        if let Some(Value::Short(f)) = c.get("Fire") {
            m.fire_ticks = *f as i32;
        }
        m.effects = crate::game::effects::Effects::from_nbt(&c);
        if c.int("IsBaby") == Some(1) {
            let dur = m.def().baby.as_ref().map(|b| b.duration).unwrap_or(1200) * 20;
            m.baby_ticks = c.int("Age").map(|a| (-a) as i32).filter(|&a| a > 0).unwrap_or(dur);
        }
        m.love = c.int("InLove").unwrap_or(0).max(0) as i32;
        m.breed_cd = c.int("BreedCooldown").unwrap_or(0).max(0) as i32;
        m.saddled = c.int("Saddled") == Some(1);
        m.tamed = c.int("IsTamed") == Some(1);
        m.owner = c.int("OwnerNew").filter(|&o| o != -1);
        m.temper = c.int("Temper").unwrap_or(0) as i32;
        m.knot_wait = c.int("LeasherID").filter(|&k| k != -1 && k != 0);
        if let Some(v) = c.int("Variant") {
            m.variant = v as i32;
        }
        if villager::has_mark(m.def()) {
            m.mark = c.int("MarkVariant").unwrap_or(0) as i32;
        } else if m.def().custom.is_none() {
            // 馬・熱帯魚の模様と 2 つめの色（無ければ定義の値のまま）
            if let Some(v) = c.int("MarkVariant") {
                m.mark = v as i32;
            }
            if let Some(Value::Byte(v)) = c.get("Color2") {
                m.color2 = *v as i32;
            }
        }
        if matches!(m.def().id.as_str(), "minecraft:villager_v2" | "minecraft:zombie_villager_v2") {
            m.skin = c.int("SkinID").unwrap_or(0).clamp(0, 5) as i32;
        }
        if m.def().id == "minecraft:salmon" {
            // 大きさは BDS と同じく definitions の組で持つ
            if let Some(Value::List(_, l)) = c.get("definitions") {
                let has = |n: &str| l.iter().any(|x| matches!(x, Value::String(s) if s == n));
                m.size_k = if has("+minecraft:scale_small") { 0.5 } else if has("+minecraft:scale_large") { 1.5 } else { 1.0 };
            }
        }
        if m.def().id == "minecraft:hopper_minecart" {
            m.cart_lock = matches!(c.get("definitions"), Some(Value::List(_, l)) if l.iter().any(|x| matches!(x, Value::String(s) if s == "+minecraft:hopper_inactive")));
        }
        if slime::is_slime(m) {
            slime::apply(m, false);
        }
        if let Some(o) = c.compound("Offers") {
            let offers = trade::offers_from_nbt(o, &shared.tables);
            if !offers.is_empty() {
                m.trade = Some(Box::new(trade::TradeState { offers, exp: c.int("TradeExperience").unwrap_or(0) as i32, restocked: 0, need: custom_trade(m.def()).and_then(|t| tables().trades.get(&t.table)).map(|t| t.needs()).unwrap_or_default() }));
            }
        }
        if let Some(Value::List(_, j)) = c.get("KaroJobSite") {
            let v: Vec<i32> = j.iter().filter_map(|x| if let Value::Int(i) = x { Some(*i) } else { None }).collect();
            if v.len() == 3 {
                m.job_site = Some([v[0], v[1], v[2]]);
            }
        }
        m.cure = cure_of(&c);
        vlife::load(m, &c);
        m.raid_id = c.int("KaroRaid").unwrap_or(0).max(0) as u32;
        // IsIllagerCaptain は BDS の記録と、できた時から前哨基地に居る隊長（worldgen の jigsaw.rs）
        m.captain = c.int("KaroCaptain").or(c.int("IsIllagerCaptain")) == Some(1);
        m.ai.x.rm.patrol = c.int("KaroPatrol") == Some(1);
        m.carried = c.int("KaroCarried").map(|b| b as u32).filter(|b| shared.blocks.by_hash(*b).is_some());
        m.door_break = c.int("KaroBreakDoors").unwrap_or(0).clamp(0, 2) as u8;
        m.player_made = c.int("KaroPlayerMade").unwrap_or(0) != 0;
        if let Some(t) = c.int("KaroConvertIn").filter(|&t| t > 0) {
            m.convert_at = m.age + t as u64;
        }
        m.chested = c.int("Chested") == Some(1);
        // 入っている場所のいちばん後ろまで読む（枠の数が合わなくても、読まずに消さない）
        let used = match c.get("ChestItems") {
            Some(Value::List(_, items)) => items.iter().filter_map(|it| if let Value::Compound(it) = it { it.int("Slot").map(|s| (s as u8 as usize + 1).min(64)) } else { None }).max().unwrap_or(0),
            _ => 0,
        };
        if m.strength > 0 {
            // 前の版のラマは強さを保存せず 15 枠だった: 入っている物が全部入る強さにする
            m.strength = (c.int("Strength").unwrap_or(2).clamp(1, 5) as u8).max((used.saturating_sub(1).div_ceil(3)).min(5) as u8);
        }
        if let Some(Value::List(_, items)) = c.get("ChestItems") {
            // ピグリンの 8 枠は、触っても開かない（ride::inventory_size には入れない）
            if let Some(n) = ride::inventory_size(m).or((m.def().id == piglin::ID).then_some(piglin::SLOTS)) {
                let n = n.max(used);
                let mut inv = vec![None; n];
                for it in items {
                    if let Value::Compound(it) = it {
                        if let Some((slot, st)) = crate::game::inventory::stack_from_nbt(it, &shared.tables) {
                            if (slot as usize) < n {
                                inv[slot as usize] = Some(st);
                            }
                        }
                    }
                }
                m.inv = Some(inv);
            }
        }
        if let Some(dc) = c.compound("KaroDecor") {
            m.decor = crate::game::inventory::stack_from_nbt(dc, &shared.tables).map(|x| x.1);
        }
        // BDS の体の物（Armor の 5 番目）: 馬は持ち物の 1 番、ラマ・狼・ハッピーガストは decor
        if let Some(b) = armor_stand::read_list(&c, "Armor", &shared.tables).get(4).cloned().flatten() {
            if ride::mount_slots(&m.def().id).is_some_and(|x| x.1.is_some()) {
                if let Some(inv) = m.inv.as_mut().filter(|v| v.len() > 1 && v[1].is_none()) {
                    inv[1] = Some(b);
                }
            } else if m.decor.is_none() && matches!(m.def().id.as_str(), "minecraft:llama" | "minecraft:trader_llama" | "minecraft:wolf" | "minecraft:happy_ghast") {
                m.decor = Some(b);
            }
        }
        ride::refresh_body(m, &shared.tables);
        tame::load(m, &c);
        goat::load(m, &c);
        axolotl::load(m, &c);
        if let Some(Value::List(_, tags)) = c.get("Tags") {
            let t: Vec<String> = tags.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect();
            if !t.is_empty() {
                shared.ws.entity_tags.lock().unwrap().insert(rid, t);
            }
        }
        rid
    }

    /// そのチャンクのエンティティの記録を読み終えたか（ScriptAPI の createTickingArea の待ち）。
    /// まだなら次の tick に読みに行かせる（ふだんのティック領域の読み込みは 1 秒に 1 回）
    pub fn chunk_entities_loaded(&mut self, dim: i32, cx: i32, cz: i32) -> bool {
        let ok = self.loaded.contains(&(dim, cx, cz));
        if !ok {
            self.load_more = true;
        }
        ok
    }
    /// その次元・チャンクのエンティティを動かすか（人から tick-distance の中・/tickingarea の中）。落とし物の年齢と動きに使う。
    /// ワールドの無い次元（KARO_WORLD=none）は保存できないので、前と同じくいつも動かす。
    pub fn ticks_chunk(&self, shared: &Shared, dim: i32, c: (i32, i32)) -> bool {
        shared.world_in(dim).is_none() || self.near_set.contains(&(dim, c.0, c.1)) || shared.ws.in_ticking_area_in(dim, c)
    }

    /// そのチャンクのエンティティを読み込んであるか（読み込んでいない所の落とし物は記録へ書いて手放す）
    pub fn chunk_loaded(&self, dim: i32, c: (i32, i32)) -> bool {
        self.loaded.contains(&(dim, c.0, c.1))
    }

    /// 箱（今の次元）に体が重なるモブと落とし物の記録（/structure save。人・経験値・飛び道具は入れない）。Pos は lo からの相対
    pub fn capture_box(&self, shared: &Shared, items: &ItemMap, lo: [i32; 3], size: [i32; 3]) -> Vec<Compound> {
        let d = crate::game::dim::current();
        let inside = |p: [f32; 3], w: f32, h: f32| (0..3).all(|i| {
            let (a, b) = if i == 1 { (p[1], p[1] + h) } else { (p[i] - w / 2.0, p[i] + w / 2.0) };
            b > lo[i] as f32 && a < (lo[i] + size[i]) as f32
        });
        let mut ids: Vec<u64> = self.list.values().filter(|m| {
            let (w, h) = body_box(m);
            m.dim == d && m.dead.is_none() && !m.boss && inside([m.pos[0], m.pos[1] - m.base_off(), m.pos[2]], w, h)
        }).map(|m| m.rid).collect();
        ids.sort();
        let knots = self.knot_key_map();
        let mut v: Vec<Compound> = ids.iter().map(|&rid| {
            let tags = shared.ws.entity_tags.lock().unwrap().get(&rid).cloned().unwrap_or_default();
            mob_nbt(&self.list[&rid], &tags, Some(shared), &knots, &riders_of(self.list.values(), rid))
        }).collect();
        let mut its: Vec<_> = items.values().filter(|e| e.dim == d && inside(e.pos, 0.25, 0.25)).collect();
        its.sort_by_key(|e| e.rid);
        v.extend(its.into_iter().map(|e| crate::game::entities::item_nbt(e, shared)));
        for c in &mut v {
            if let Some(p) = float_list(c, "Pos").filter(|p| p.len() == 3) {
                c.insert("Pos", f3([p[0] - lo[0] as f32, p[1] - lo[1] as f32, p[2] - lo[2] as f32]));
            }
        }
        v
    }

    /// 構造物の中のモブと落とし物を出す（今の次元）。番号は新しく付け、乗り手・結び目のつながりは中のものどうしだけ付け直す
    pub fn place_box(&mut self, shared: &Shared, list: &[Compound], to: [i32; 3], size: [i32; 3], rot: u8, mirror: (bool, bool)) {
        use crate::game::structures::{transform_pos, transform_yaw};
        let mut uids: HashMap<i64, i64> = HashMap::new();
        for c in list {
            if let Some(u) = c.int("UniqueID") {
                let n = -(1 + (self.rng.f32() as f64 * 1e15) as i64) * 1024 - uids.len() as i64;
                uids.entry(u).or_insert(n);
            }
        }
        for c in list {
            let mut c = c.clone();
            let id = c.str("identifier").unwrap_or("").to_string();
            let Some(p) = float_list(&c, "Pos").filter(|p| p.len() == 3) else { continue };
            let q = transform_pos([p[0], p[1], p[2]], size, rot, mirror);
            let q = [q[0] + to[0] as f32, q[1] + to[1] as f32, q[2] + to[2] as f32];
            let r = float_list(&c, "Rotation").unwrap_or_default();
            let yaw = transform_yaw(r.first().copied().unwrap_or(0.0), rot, mirror);
            c.insert("Pos", f3(q));
            c.insert("Rotation", Value::List(5, vec![Value::Float(yaw), Value::Float(r.get(1).copied().unwrap_or(0.0))]));
            match c.int("UniqueID").and_then(|u| uids.get(&u).copied()) {
                Some(u) => {
                    c.insert("UniqueID", Value::Long(u));
                }
                None => c.0.retain(|(k, _)| k != "UniqueID"),
            };
            match c.int("LeasherID").and_then(|u| uids.get(&u).copied()) {
                Some(u) => {
                    c.insert("LeasherID", Value::Long(u));
                }
                None => c.0.retain(|(k, _)| k != "LeasherID"),
            }
            if let Some(Value::List(t, l)) = c.get("LinksTag").cloned() {
                let l = l.into_iter().filter_map(|v| {
                    let Value::Compound(mut e) = v else { return None };
                    let u = *uids.get(&e.int("entityID")?)?;
                    e.insert("entityID", Value::Long(u));
                    Some(Value::Compound(e))
                });
                c.insert("LinksTag", Value::List(t, l.collect()));
            }
            hanging::turn(&mut c, yaw);
            self.reuse_rid = None;
            if id == ITEM_ID {
                self.found_items.push((crate::game::dim::current(), c));
            } else if arrows::is_saved_id(&id) {
                arrows::restore(self, shared, &c);
            } else if hanging::is_hang_id(&id) {
                hanging::load(self, shared, &c);
            } else if let Some(def) = tables().find(&id) {
                let rid = self.restore_one(shared, def, &c, q);
                if let Some(dp) = c.compound("DynamicProperties").filter(|d| !d.0.is_empty()) {
                    crate::script::import_entity_bds_dps(rid.to_string(), dp.clone());
                }
            }
        }
    }

    /// 前の本体から引き継いだ落とし物を、手元で扱い始めた（held_items）
    pub fn hold_item(&mut self, dim: i32, c: (i32, i32), uid: u64) {
        self.held_items.entry((dim, c.0, c.1)).or_default().insert(uid);
    }

    /// そのチャンクの記録を読み、モブを出す。落とし物（minecraft:item）は found_items へ（mobs::tick が出す）。読めないもの・知らないものはそのまま残す。
    fn load_chunk(&mut self, shared: &Shared, cx: i32, cz: i32) {
        // BDS のワールドにある絵画・結び目（globals の actorprefix。0x32 が無いチャンクにもある）
        let t0 = std::time::Instant::now();
        let bds = hanging::Bds::take(self, shared, cx, cz);
        let t1 = std::time::Instant::now();
        // 入れ物の宝の表を中身にする（ホッパー・比較器・発射装置が読む前に）
        crate::game::loot::unpack_chunk(shared, cx, cz);
        LOAD_US[0].fetch_add((t1 - t0).as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        LOAD_US[1].fetch_add(t1.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        let Some(w) = shared.world() else { return };
        // このチャンクの記録の矢・トライデントは読み戻した（store_chunk が今のもので置き換えてよい）
        self.shots_read.insert((crate::game::dim::current(), cx, cz));
        let held = self.held_items.remove(&(crate::game::dim::current(), cx, cz)).unwrap_or_default();
        let raw = w.raw_record(cx, cz, TAG_ENTITY, &shared.blocks, shared.fallback_block);
        if raw.is_none() && bds.is_empty() {
            return;
        }
        // 0x32（karo が書いたもの）のあとに BDS の actorprefix のもの（StorageKey つき）
        let list: Vec<(Option<String>, Compound)> = raw
            .map(|r| crate::world::source::read_block_entities(&r))
            .unwrap_or_default()
            .into_iter()
            .map(|c| (None, c))
            .chain(bds.into_iter().map(|(sk, c)| (Some(sk), c)))
            .collect();
        self.load_list(shared, cx, cz, list, &held);
    }

    /// BDS の記録を読み終える前に読み込んだチャンク（起動・入れ替えの直後だけ。hanging::Bds::ready）の BDS の分を、読み終えてから取り込む。
    /// もう手放したチャンクは飛ばす（記録は残っているので、次に読み込んだときに出る）
    fn late_bds(&mut self, shared: &Shared, t0: std::time::Instant, budget: std::time::Duration) {
        while let Some((d, cx, cz)) = self.bds.next_waiting(shared) {
            if !self.loaded.contains(&(d, cx, cz)) {
                continue;
            }
            let _dim = crate::game::dim::enter(d);
            let list: Vec<(Option<String>, Compound)> = hanging::Bds::take(self, shared, cx, cz).into_iter().map(|(sk, c)| (Some(sk), c)).collect();
            if !list.is_empty() {
                self.load_list(shared, cx, cz, list, &Default::default());
            }
            if t0.elapsed() >= budget {
                return;
            }
        }
    }

    /// 記録のモブ・落とし物・矢などを出す（load_chunk・late_bds）。held = 入れ替えで引き継いで、もう手元にある落とし物
    fn load_list(&mut self, shared: &Shared, cx: i32, cz: i32, list: Vec<(Option<String>, Compound)>, held: &std::collections::HashSet<u64>) {
        let mut keep = vec![];
        let mut n = 0;
        for (from_bds, mut c) in list {
            // 宝箱つきトロッコなどの宝の表
            if c.get("LootTable").is_some() {
                let p = float_list(&c, "Pos").filter(|p| p.len() == 3).map(|p| [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]).unwrap_or([cx * 16, 64, cz * 16]);
                crate::game::loot::unpack_compound(shared, &mut c, p);
            }
            let id = c.str("identifier").unwrap_or("").to_string();
            // 落とし物（entities.rs の item_nbt。BDS の記録の minecraft:item も同じ形）
            if id == ITEM_ID {
                if c.int("UniqueID").is_some_and(|u| u > 0 && held.contains(&(u as u64))) {
                    continue;
                }
                self.found_items.push((crate::game::dim::current(), c));
                if let Some(sk) = from_bds {
                    self.bds.taken_mob(sk);
                }
                continue;
            }
            // 刺さったトライデント・矢（arrows.rs）
            if arrows::is_saved_id(&id) {
                if arrows::restore(self, shared, &c).is_some() {
                    n += 1;
                }
                if let Some(sk) = from_bds {
                    self.bds.taken_mob(sk);
                }
                continue;
            }
            // 前と同じ番号で出す（BDS から取り込んだものは負の大きな数なので、新しい番号になる）
            self.reuse_rid = c.int("UniqueID").filter(|&u| u > 0).map(|u| u as u64);
            // もう出ている（同じ番号・同じ種類）なら読まない。12/14 Earth: スクリプトが mobs のまだ読んでいないチャンクに出したゲートを
            // save_all が記録へ書き、あとでそのチャンクを読むと同じゲートがもう 1 体、新しい番号（動的プロパティ空）で出ていた
            // （「中央台帳と接続されていません」の D 級ゲート 40827033 と 40827035）
            if let Some(u) = self.reuse_rid {
                if self.list.get(&u).is_some_and(|m| m.dim == crate::game::dim::current() && m.def().id == id) {
                    self.reuse_rid = None;
                    keep.push(c);
                    continue;
                }
            }
            // 絵画・結び目（hanging.rs）
            if hanging::is_hang_id(&id) {
                let got = hanging::load(self, shared, &c);
                self.reuse_rid = None;
                if got.is_some() {
                    n += 1;
                } else {
                    keep.push(c);
                }
                continue;
            }
            let Some(def) = tables().find(&id) else {
                self.reuse_rid = None;
                keep.push(c);
                continue;
            };
            let Some(p) = float_list(&c, "Pos").filter(|p| p.len() == 3) else {
                self.reuse_rid = None;
                continue;
            };
            // BDS の記録から読んだ: 取り込み済みにする（書くのはチャンクを保存したあと。hanging::flush_taken）
            if let Some(sk) = from_bds {
                self.bds.taken_mob(sk);
            }
            let rid = self.restore_one(shared, def, &c, [p[0], p[1], p[2]]);
            // BDS のときの動的プロパティ（取り込みで NBT に残っている。KDS で保存したものも bds_extra に持ち越す）→ スクリプトの store へ（値がまだ無いときだけ）
            if let Some(dp) = c.compound("DynamicProperties").filter(|d| !d.0.is_empty()) {
                crate::script::import_entity_bds_dps(rid.to_string(), dp.clone());
            }
            n += 1;
        }
        // 読んだモブは記録に残したままにする（12/8）。前は記録から外していたので、30 秒ごとのチャンクの保存が「モブの居ない記録」を書き、
        // 次の save_all（store_chunk が記録の知っているモブを今のモブで置き換える）より前に落ちると、読み込んでいたチャンクのモブ
        // （飼っている動物・村人の取引・名前つき・防具立て）がすべて消えていた。残しておけば、落ちても最後に書いた所へ戻るだけ。
        let _ = keep;
        if n > 0 && dbg() {
            eprintln!("モブ: チャンク {cx},{cz} から {n} 体を読んだ");
        }
    }

    /// そのチャンクにいる、残すモブを記録へ書く（記録にある知らない物はそのまま）。remove なら手放す。
    /// `read`: このチャンクの記録をいま読み込んである（記録のモブは self.list に出ている）。
    /// 読み込んでいないチャンクを書くとき（残すモブが歩いて入った・save_all）は、記録にしかいないモブを捨てない。
    /// 12/17 #1561: 読み込んでいないのに「知っている種類」を全部捨てて書き直し、Earth の防具立て 3 体が記録から消えていた。
    ///
    /// 落とし物（items）も同じ記録に書く（minecraft:item。Minecraft Wiki「Bedrock Edition level format/Entity format」の
    /// Item entity: Age・Health・Item・OwnerID と共通の identifier・Pos・Motion・UniqueID）。返すのは書いた落とし物の番号
    /// （remove のとき、呼ぶ側が Entities::items から外して RemoveActor を送る）。
    fn store_chunk(&mut self, shared: &Shared, cx: i32, cz: i32, remove: bool, read: bool, items: &ItemMap, out: &mut Outbox) -> Vec<u64> {
        let Some(w) = shared.world() else { return vec![] };
        let d = crate::game::dim::current();
        let item_ids: Vec<u64> = items.values().filter(|e| e.dim == d && crate::game::entities::item_chunk(e) == (cx, cz)).map(|e| e.rid).collect();
        let ids: Vec<u64> = self.list.values().filter(|m| m.chunk() == (cx, cz) && m.dim == d && !m.boss).map(|m| m.rid).collect();
        // 刺さったトライデント・拾える矢（arrows.rs。12/13 まで保存していなかった）
        let shots: Vec<u64> = self.arrows.values().filter(|a| a.dim == d && arrows::arrow_chunk(a) == (cx, cz) && arrows::savable(a)).map(|a| a.rid).collect();
        let old = w.raw_record(cx, cz, TAG_ENTITY, &shared.blocks, shared.fallback_block);
        // モブがいなくて記録も無いチャンクは書かない（12/11: 何もいないチャンクにも空の記録を書いていて、
        // 8 人が一度に離れると 648 チャンクぶんで 2.8 秒止まった）
        if ids.is_empty() && shots.is_empty() && item_ids.is_empty() && old.as_ref().is_none_or(|r| r.is_empty()) {
            // 手放したら「読んである」の印も外す。残っていると、あとで飛んで入った矢・トライデントを下で手放さず、
            // 記録とメモリの両方に残って、読み込んだとき 2 本になっていた（12/22）
            if remove {
                self.shots_read.remove(&(d, cx, cz));
            }
            self.held_items.remove(&(d, cx, cz));
            return vec![];
        }
        // 記録の矢・トライデントは、読み戻してあれば今のもので置き換える（読んでいないチャンクの分はそのまま）
        let shots_read = self.shots_read.contains(&(d, cx, cz));
        let live: HashSet<u64> = if read { HashSet::new() } else { self.list.keys().copied().collect() };
        let held = self.held_items.get(&(d, cx, cz));
        let mut keep: Vec<Compound> = old
            .map(|r| crate::world::source::read_block_entities(&r))
            .unwrap_or_default()
            .into_iter()
            .filter(|c| {
                let id = c.str("identifier").unwrap_or("");
                if shots_read && arrows::is_saved_id(id) {
                    return false;
                }
                // 落とし物: 読み込んであれば記録の分は手元に出ている（今のもので書き直す）。読んでいなければ、手元で扱っていないものは残す
                if id == ITEM_ID {
                    return !read && !c.int("UniqueID").is_some_and(|u| u > 0 && (held.is_some_and(|h| h.contains(&(u as u64))) || items.get(&(u as u64)).is_some_and(|e| e.dim == d)));
                }
                if tables().find(id).is_none() {
                    return true;
                }
                // 読み込んである: 記録のモブはいま手元にいる分で書き直す
                if read {
                    return false;
                }
                // 読み込んでいない: 記録にしかいないモブは残す。手元に同じ番号がいれば、そちらを正とする（二重にしない）
                !c.int("UniqueID").is_some_and(|u| u > 0 && live.contains(&(u as u64)))
            })
            .collect();
        for &rid in &shots {
            let tags = shared.ws.entity_tags.lock().unwrap().get(&rid).cloned().unwrap_or_default();
            keep.push(arrows::save_nbt(&self.arrows[&rid], shared, &tags));
        }
        for &rid in &item_ids {
            keep.push(crate::game::entities::item_nbt(&items[&rid], shared));
        }
        let knots = self.knot_key_map();
        for &rid in &ids {
            let m = &self.list[&rid];
            if savable(m) {
                let tags = shared.ws.entity_tags.lock().unwrap().get(&rid).cloned().unwrap_or_default();
                keep.push(mob_nbt(m, &tags, Some(shared), &knots, &riders_of(self.list.values(), rid)));
            }
        }
        let mut wr = Writer::new();
        for c in &keep {
            nbt::write_root(&mut wr, Enc::LittleEndian, "", &Value::Compound(c.clone()));
        }
        // 書けなかった（チャンクが読めない・地形がまだ無い BDS の記録だけのチャンク）ときは手放さない。
        // 前は書けたかを見ずに手放していて、書けなかったチャンクのモブ・落とし物は記録にもメモリにも残らず消えた（#1388）。
        // 手元に持ったままなら、次の秒の stray の手放しでもう一度書く
        if !w.set_raw_record(cx, cz, TAG_ENTITY, Some(wr.into_inner()), &shared.blocks, shared.fallback_block) {
            if remove && store_fail_first(d, cx, cz) {
                eprintln!("モブ: チャンク {cx},{cz}（次元 {d}）の記録を書けないので、モブ {} 体・落とし物 {} 個を手放さずに持つ", ids.len(), item_ids.len());
            }
            return vec![];
        }
        // 読んでいないチャンクに書いて、手元にも持ったままの物（手放すなら、これからは記録の方が正しい）
        if read || remove || item_ids.is_empty() {
            self.held_items.remove(&(d, cx, cz));
        } else {
            self.held_items.insert((d, cx, cz), item_ids.iter().copied().collect());
        }
        if remove {
            // 結び目を手放す: つないだモブがまだ手元（隣のチャンク）にいれば、結び目待ちにする。前はリードが切れて落ち、あとで書くモブの
            // LeasherID も失われた（12/22 資源3: 離れて戻るとリードが勝手に切れている。BDS 1.26.70.3 は付いたまま）
            for &rid in &ids {
                if let Some(&key) = knots.get(&rid) {
                    for o in self.list.values_mut().filter(|o| o.knot == Some(rid)) {
                        o.knot = None;
                        o.knot_wait = Some(key);
                        o.meta_dirty = true;
                    }
                }
            }
            for rid in ids {
                // 記録に書いたモブは戻ってくる。書かなかったモブ（残さない・倒れている）はもう戻らない
                if self.list.get(&rid).is_some_and(savable) {
                    self.stow(shared, rid, out);
                } else {
                    self.remove(shared, rid, out);
                }
            }
            // 書いた矢・トライデントは手放す（次に読み込んだとき記録から戻す）
            for &rid in &shots {
                if let Some(a) = self.arrows.remove(&rid) {
                    send_to(out, &a.viewers, &pk::remove_actor(rid as i64));
                }
            }
            self.shots_read.remove(&(d, cx, cz));
        } else if !shots_read {
            // 記録を読んでいないチャンクへ飛んで出た物は、書いたら手放す（記録とメモリの両方に持たない。読み込んだとき続きから動く）。
            // 持ったままだと、読んでいないので前に書いた分を消せず、save_all のたびに同じ物が 1 本ずつ増え、飛び去ったあとの記録にも残る
            for &rid in &shots {
                if let Some(a) = self.arrows.remove(&rid) {
                    self.shots_gone.push((rid, a.viewers));
                }
            }
        }
        item_ids
    }

    /// まわり 3×3 のチャンクが全部読み込んであるか（リードの両端は隣のチャンクまで。結び目・つないだモブがいないと言えるのはこのときだけ）
    pub(super) fn around_loaded(&self, dim: i32, c: (i32, i32)) -> bool {
        (-1..=1).all(|x| (-1..=1).all(|z| self.loaded.contains(&(dim, c.0 + x, c.1 + z))))
    }

    /// 結び目の runtime id → UniqueID（保存の LeasherID）
    fn knot_key_map(&self) -> HashMap<u64, i64> {
        self.list.values().filter_map(|m| match m.hang.as_deref() { Some(hanging::Hang::Knot { key }) => Some((m.rid, *key)), _ => None }).collect()
    }

    /// 止める・入れ替えるときに記録に書かれず、次の本体に出てこない物の番号。
    /// ドラゴンとそのクリスタルは記録に書かず、起こし直すたびに新しい番号で出し直す（dragon.rs。覚えているのは体力と本数だけ）ので、ここに入れる
    pub fn lost_at_stop(&self) -> Vec<u64> {
        let mobs = self.list.values().filter(|m| m.boss || !savable(m)).map(|m| m.rid);
        let shots = self.arrows.values().filter(|a| !arrows::savable(a)).map(|a| a.rid);
        mobs.chain(shots).chain(self.falling.keys().copied()).chain(self.clouds.keys().copied()).chain(self.eyes.iter().map(|e| e.rid)).chain(self.thrown.keys().copied()).chain(self.tnt.keys().copied()).chain(self.rockets.keys().copied()).chain(self.hooks.keys().copied()).collect()
    }

    /// 全部を記録へ書く（止めるとき・ときどき）。
    /// 落とし物（items）も、いる所のチャンクの記録へ書く（止める・入れ替え・1 分ごと）。
    pub fn save_all(&mut self, shared: &Shared, items: &ItemMap) {
        let mut out = Outbox::new();
        let chunks: HashSet<(i32, i32, i32)> = self
            .loaded
            .iter()
            .copied()
            .chain(self.list.values().map(|m| (m.dim, m.chunk().0, m.chunk().1)))
            .chain(self.arrows.values().filter(|a| arrows::savable(a)).map(|a| (a.dim, arrows::arrow_chunk(a).0, arrows::arrow_chunk(a).1)))
            .chain(items.values().map(|e| (e.dim, crate::game::entities::item_chunk(e).0, crate::game::entities::item_chunk(e).1)))
            .chain(self.held_items.keys().copied())
            .collect();
        for (d, cx, cz) in chunks {
            let _dim = crate::game::dim::enter(d);
            let read = self.loaded.contains(&(d, cx, cz));
            self.store_chunk(shared, cx, cz, false, read, items, &mut out);
        }
        self.bds.write_taken(shared);
    }
}

// ---- ダメージ・死ぬ ----

/// 出どころ。
pub struct Hit {
    pub player: Option<(ConnId, i32)>,
    pub fire: bool,
    /// 当てた方向（ノックバック）
    pub from: Option<[f32; 3]>,
    pub kb: f32,
    /// BDS のダメージの種類（damage_sensor の cause と比べる）
    pub cause: &'static str,
}

impl Mob {
    /// 効果を付ける（ticks -1 = ずっと）。アンデッドに毒・再生は効かず（致死毒は効く。BDS 1.26.70.3 12/22）、即時回復/ダメージは逆になる。
    pub fn add_effect(&mut self, id: i32, amplifier: i32, ticks: i32, particles: bool, out: &mut Outbox) -> bool {
        use crate::game::effects as fx;
        let d = self.def();
        if d.undead && matches!(id, fx::POISON | fx::REGENERATION) {
            return false;
        }
        // mob_effect_immunity（乾いたスケルトンの弱体化・オウムガイの毒。more.rs）
        if more::immune(self, id) {
            return false;
        }
        // もう付いている効果の付け直しでは、effectAdd は before も after も出ない。即時の効果は出る（BDS 1.26.70.3）
        let had = self.effects.list.iter().any(|e| e.id == id);
        let Some(ticks) = (if had { Some(ticks) } else { crate::script::events::effect_before(|| crate::script::events::mdesc(self), id, ticks) }) else { return false };
        if fx::is_instant(id) {
            if crate::script::events::wants(crate::script::events::k::EFFECT) {
                crate::script::events::effect_added(crate::script::events::mdesc(self), id, amplifier, ticks);
            }
            // 満腹はモブには何も起きない（BDS 1.26.70.3 12/22。前は即時ダメージと同じ 6 の傷が入っていた）
            if id != fx::SATURATION {
                self.instant(id, amplifier, 1.0, false, None, out);
            }
            return true;
        }
        let e = fx::Effect { id, amplifier, ticks, age: 0, particles, ambient: false };
        let Some((e, old)) = self.effects.add(e) else { return false };
        if !had && crate::script::events::wants(crate::script::events::k::EFFECT) {
            crate::script::events::effect_added(crate::script::events::mdesc(self), e.id, e.amplifier, e.ticks);
        }
        send_to(out, &self.viewers, &fx::mob_effect(self.rid, if old.is_some() { 2 } else { 1 }, &e, 0));
        self.meta_dirty = true;
        if id == fx::HEALTH_BOOST {
            self.max_hp_changed(out);
        }
        true
    }
    /// 即時回復・即時ダメージ（k = 効き目の割合。スプラッシュは離れるほど弱い）。
    /// BDS 1.26.70.3: 量は 回復 4×2^段・ダメージ 6×2^段 に k を掛けて四捨五入。アンデッドは逆になり、
    /// 回復で受ける傷は回復の量（I で 4・II で 8。Java の 6・12 ではない）、ダメージで治る量も回復の量。
    /// keep_immune = 傷を受けた直後の守りを残す（効果つきの矢: 矢の傷より小さい即時ダメージは入らない）。
    /// src = 投げた・撃った者（いれば、そこから吹き飛ぶ）。返すのは与えた傷。
    pub fn instant(&mut self, id: i32, amplifier: i32, k: f32, keep_immune: bool, src: Option<&Hit>, out: &mut Outbox) -> f32 {
        use crate::game::effects as fx;
        let d = self.def();
        let a = amplifier.clamp(0, 8);
        let heal = (id == fx::INSTANT_HEALTH) != d.undead;
        if heal {
            let amount = ((4 << a) as f32 * k).round();
            if amount <= 0.0 {
                return 0.0;
            }
            let h = crate::script::events::healing(|| crate::script::events::mdesc(self), amount, "Heal");
            let old = self.health;
            self.health = (self.health + h).min(self.max_hp());
            crate::script::events::healed(|| crate::script::events::mdesc(self), old, self.health, "Heal");
            if self.health != old {
                let max = self.max_hp();
                send_to(out, &self.viewers, &pk::update_attributes(self.rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: self.health.max(0.0), default: max }], 0));
            }
        } else {
            let base = if d.undead { 4 << a } else { 6 << a };
            let dmg = (base as f32 * k).round();
            if !keep_immune {
                self.immune_until = 0;
            }
            return self.hurt(dmg, &Hit { player: src.and_then(|h| h.player), fire: false, from: src.and_then(|h| h.from), kb: 0.0, cause: "magic" }, out);
        }
        0.0
    }
    /// 傷のない当たり（雪玉・卵・エンダーパール）: 赤くなって吹き飛ぶだけ（BDS 1.26.70.3: 出来事 2 data=3・横 0.4 上 0.4。体力の知らせは無い）。
    pub fn flinch(&mut self, hit: &Hit, out: &mut Outbox) -> bool {
        let d = self.def();
        if d.id == crystal::ID && self.dead.is_none() {
            return crystal::struck(self, hit.cause);
        }
        if heart::guarded(self) && self.dead.is_none() {
            heart::struck(self, hit);
            return true;
        }
        if self.dead.is_some() || self.health <= 0.0 || self.stand.is_some() || self.hang.is_some() || d.vehicle.is_some() || d.id == npc::ID || self.age < self.immune_until {
            return false;
        }
        self.immune_until = self.age + 10;
        self.last_damage = 0.0;
        if let Some((p, looting)) = hit.player {
            self.last_player_hit = Some((p, self.age, looting));
        }
        send_to(out, &self.viewers, &pk::actor_event(self.rid, 2, cause_id(hit.cause)));
        if let Some(f) = hit.from {
            self.knock([self.pos[0] - f[0], self.pos[2] - f[2]], 0.4);
        }
        true
    }
    /// 傷は入らなかったが、当たった合図と吹き飛びだけ起きる（BDS 1.26.70.3: 効果つきの矢の即時ダメージ。出来事 2 と吹き飛びが重なる）。
    pub fn bump(&mut self, cause: &str, dir: [f32; 2], out: &mut Outbox) {
        if self.dead.is_some() || self.health <= 0.0 {
            return;
        }
        send_to(out, &self.viewers, &pk::actor_event(self.rid, 2, cause_id(cause)));
        self.knock(dir, 0.4);
    }
    pub fn remove_effect(&mut self, id: i32, out: &mut Outbox) -> bool {
        if self.effects.remove(id).is_none() {
            return false;
        }
        send_to(out, &self.viewers, &crate::game::effects::mob_effect_remove(self.rid, id, 0));
        self.meta_dirty = true;
        if id == crate::game::effects::HEALTH_BOOST {
            self.max_hp_changed(out);
        }
        true
    }

    /// ダメージを受ける。与えた量。スクリプトの entityHurt（before で止める・量を変える、after）を通す（src/script/events.rs）
    pub fn hurt(&mut self, dmg: f32, hit: &Hit, out: &mut Outbox) -> f32 {
        if !crate::script::active() || self.dead.is_some() || dmg <= 0.0 {
            crate::script::events::clear_damager();
            return self.hurt_inner(dmg, hit, out);
        }
        let Some(dmg) = crate::script::events::mob_hurt_before(self, dmg, hit.cause, hit.player.map(|p| p.0)) else { return 0.0 };
        let was = self.immune_until;
        let dealt = self.hurt_inner(dmg, hit, out);
        // 傷 0 の当たり（丸まったアルマジロ）は、無敵時間が付き直したかで分かる
        crate::script::events::mob_hurt_after(self, dealt, hit.cause, self.immune_until != was);
        dealt
    }

    fn hurt_inner(&mut self, dmg: f32, hit: &Hit, out: &mut Outbox) -> f32 {
        let raw = dmg;
        let d = self.def();
        if self.dead.is_some() || dmg <= 0.0 || ((hit.fire || hit.cause == "magma") && d.fire_immune) {
            return 0.0;
        }
        // エンドクリスタルは、どの傷でも次の tick に爆発する（crystal.rs）
        if d.id == crystal::ID {
            return if crystal::struck(self, hit.cause) { dmg } else { 0.0 };
        }
        let Some(dmg) = vanilla_sensor(&d.id, hit.cause, dmg) else { return 0.0 };
        // 心臓から出たクリーキングは、奈落のほかでは傷つかず、揺れるだけ（heart.rs。/kill は mobs::kill で別）
        if heart::guarded(self) && hit.cause != "void" {
            heart::struck(self, hit);
            return 0.0;
        }
        // NPC は傷つかない（damage_sensor all・deals_damage no。/kill は mobs::kill で別）
        if d.id == npc::ID {
            return 0.0;
        }
        // 絵画・結び目は 1 回で壊れる（hanging.rs）
        if self.hang.is_some() {
            return hanging::hurt(self, hit);
        }
        // TNT 付きトロッコ: 火で導火線に火がつく（cart.rs）。ほかの傷は、下のふつうのトロッコと同じ
        if let Some(r) = cart::tnt_hurt(self, hit, dmg, out) {
            return r;
        }
        // 防具立ては傷では壊れない（壊れ方は種類で決まる。armor_stand.rs）
        if self.stand.is_some() {
            return armor_stand::hurt(self, dmg, hit.cause, hit.player.is_some(), out);
        }
        // ボート・トロッコ: どの原因の傷も丈夫さから引く（傷の出来事・無敵時間・吹き飛びは無い。hull.rs。前は人が殴ったときだけで、
        // ほかは体力で数えていた）
        if d.vehicle.is_some() {
            hull::hit(self, dmg);
            // 殴ったときの 0 は前のまま（呼ぶ側は、モブに傷が入ったときの後始末をしない）
            return if hit.player.is_some() && hit.cause == "entity_attack" { 0.0 } else { dmg };
        }
        let mut dmg = dmg;
        // ブリーズ（落下・投げ物）・丸まったアルマジロ（newmob.rs）
        if d.special != newmob::Special::None {
            if allay::spares(self, hit) {
                return 0.0;
            }
            match newmob::damage(self, dmg, hit.cause) {
                Some(x) if x > 0.0 => dmg = x,
                // 丸まったアルマジロの傷 0: 体力は減らないが当たりはする（BDS 1.26.70.3 12/22: 素手・サボテンで出来事 2 と吹き飛び、
                // entityHurt は damage 0。無敵時間のあいだは重ねて出ない。0 のすぐあとの 3 は 1 入る）
                Some(_) if d.special == newmob::Special::Armadillo => {
                    if self.age >= self.immune_until {
                        self.immune_until = self.age + 10;
                        self.last_damage = 0.0;
                        if let Some((p, looting)) = hit.player {
                            self.last_player_hit = Some((p, self.age, looting));
                        }
                        send_to(out, &self.viewers, &pk::actor_event(self.rid, 2, cause_id(hit.cause)));
                        if let Some(f) = hit.from {
                            self.knock([self.pos[0] - f[0], self.pos[2] - f[2]], 0.4 + hit.kb);
                        }
                    }
                    return 0.0;
                }
                _ => return 0.0,
            }
        }
        // 馬の鎧（ride.rs）・ほかのモブの防具（gear.rs）
        dmg = ride::armor_reduce(self, dmg, hit.cause);
        dmg = gear::reduce(self, dmg, hit.cause);
        // 独自モブの cannot_be_attacked（殴る・撃つ）・reflect_projectiles（飛び道具）
        if let Some(x) = d.bpx.as_deref() {
            use crate::game::bp::entity::flag;
            if (x.flags & flag::NO_ATTACK != 0 && matches!(hit.cause, "entity_attack" | "projectile")) || (x.flags & flag::REFLECT != 0 && hit.cause == "projectile") {
                return 0.0;
            }
        }
        if !d.sensors.is_empty() {
            let (mult, blocked) = custom::sense(self, hit);
            if blocked {
                return 0.0;
            }
            dmg *= mult;
        }
        // 耐性の効果: 1 段で 20% 減り、5 段以上は傷が入らない（BDS 1.26.70.3: 牛に耐性 II で 4→2.4・V と 255 で 0。12/13 測った）。
        // 奈落・飢え・自爆・override には効かない。窒息・溺れには効く（BDS 1.26.70.3: 耐性 II で applyDamage 10 → 6・埋まった牛の 2 → 1.2。人と同じ）
        if crate::game::survival::cause_resisted(hit.cause) {
            let lvl = self.effects.level(crate::game::effects::RESISTANCE);
            if lvl > 0 {
                dmg *= (1.0 - 0.2 * lvl as f32).max(0.0);
                if dmg <= 0.0 {
                    return 0.0;
                }
            }
        }
        // karo の entityDamage（before）: 防具・damage_sensor の後の量を書き換え・取消（script/kevents_dmg.rs）
        let Some(dmg) = crate::script::kevents_dmg::mob_damage(self, raw, dmg, hit.cause, hit.player.map(|p| p.0)) else { return 0.0 };
        let mut left = dmg;
        if self.age < self.immune_until {
            left -= self.last_damage;
            if left <= 0.0 {
                return 0.0;
            }
        } else {
            self.last_damage = 0.0;
        }
        self.immune_until = self.age + 10;
        self.last_damage = self.last_damage.max(dmg);
        self.health -= left;
        self.far_since = 0; // 消えるまでの 30 秒を数え直す（fades）
        if d.id == shulker::ID {
            shulker::hurt(self, false);
        }
        // 虫食い: 10% で 1〜2 匹
        if self.effects.has(crate::game::effects::INFESTED) {
            let mut r = Rng::new();
            if r.f32() < 0.1 {
                self.infest = self.infest.saturating_add(1 + (r.f32() < 0.5) as u8);
            }
        }
        if let Some((p, looting)) = hit.player {
            self.last_player_hit = Some((p, self.age, looting));
        }
        if d.bpx.is_some() {
            custom::hurt_note(self, hit);
        }
        if d.id == axolotl::ID {
            axolotl::hurt(self, left, hit.cause);
        }
        if hit.player.is_none() && self.health > 0.0 {
            ai::env_panic(self, hit.cause);
        }
        if d.id == piglin::ID && matches!(hit.cause, "entity_attack" | "projectile") {
            piglin::attacked(self);
        }
        // data は傷の種類（BDS は殴られたとき 2 = entity_attack。12/8 gt-join griefduel。ほかの種類は測っていないので 0 のまま）
        // 倒れる傷では出さない（BDS 1.26.70.3: 殴る・/damage・落ちるで倒れたときは死んだ知らせ 3 だけ）
        if self.health > 0.0 {
            send_to(out, &self.viewers, &pk::actor_event(self.rid, 2, cause_id(hit.cause)));
        }
        // 減った体力を知らせる（BDS 1.26.70.3: 傷のたびに UpdateAttributes の minecraft:health。12/10 までは送っていなかった）
        let max = self.max_hp();
        send_to(out, &self.viewers, &pk::update_attributes(self.rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: self.health.max(0.0), default: max }], 0));
        // 人に殴られた村人は怒る（出来事 22。BDS 1.26.70.3）。ネコも、倒れない傷なら同じ粒（12/24 bp/KaroSn1）
        if hit.player.is_some() && hit.cause == "entity_attack" && (d.id == "minecraft:villager_v2" || d.id == "minecraft:cat" && self.health > 0.0) {
            send_to(out, &self.viewers, &pk::actor_event(self.rid, 22, 0));
        }
        look::hurt(self, left, out);
        if let Some(f) = hit.from.filter(|_| d.id != shulker::ID) {
            // BDS 1.26.70.3 で tick ごとの位置を測った（12/10 tools/use-cmp/hit.py）: 横 0.4・上 0.4 で飛び出し、
            // 1 tick めは地面の摩擦（0.546）が効いて、そのあと空気（0.91）。横は 0.40→0.22→0.20→0.18、合わせて約 2.0 ブロック・高さ 1.15。
            // 地面にいたかは変えない（体の動きが「動く前に地面にいたか」で摩擦を決める）。
            // 12/10 までは横 0.27 で「空中にいる」ことにしていて、合計は同じでも出だしが遅かった。
            // 速さの知らせ（SetActorMotion）は送らない。BDS は位置の知らせだけで飛ばして見せる（毎 tick 送っている）
            self.knock([self.pos[0] - f[0], self.pos[2] - f[2]], 0.4 + hit.kb);
        }
        left
    }
    /// 吹き飛び: 今の横の速さを半分にして、向き × 強さ を足す。上は、地面にいるときだけ 0.4（飛んでいるブレイズは横だけ）。
    /// BDS 1.26.70.3: 続けて当たると 0.4→0.6→0.7 と重なる。衝撃（punch）の矢は 0.4 のあと 0.64×段 がもう 1 回（I 0.84・II 1.48）。
    pub fn knock(&mut self, dir: [f32; 2], power: f32) {
        let d = self.def();
        if self.dead.is_some() || self.stand.is_some() || self.hang.is_some() || d.vehicle.is_some() {
            return;
        }
        let l = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        let (dx, dz) = if l > 1e-3 { (dir[0] / l, dir[1] / l) } else { (0.0, 0.0) };
        let k = (1.0 - more2::kb_resist(self).unwrap_or(d.kb_resist)).max(0.0);
        self.vel[0] = self.vel[0] / 2.0 + dx * power * k;
        self.vel[2] = self.vel[2] / 2.0 + dz * power * k;
        if self.on_ground || d.flies == false && self.vel[1].abs() < 0.1 {
            self.vel[1] = 0.4 * k;
        }
        self.ai.stun = 10;
    }
    /// ScriptAPI の applyKnockback(横の力, 縦の力)。BDS 1.26.70.3 で牛・ホグリン・アイアンゴーレムの tick ごとの位置と速さを測った（12/22 KaroMbG）:
    /// 横 = 今の半分 + 力×0.4×(1−耐性)・縦 = min(今の半分 + 力×1.2×(1−耐性), 力)。耐性 1 は何も変わらない。
    /// 前は力をそのまま速さにして足していて、2.5 倍飛び、ウォーデンやゴーレムも飛んだ
    pub fn script_knock(&mut self, x: f32, z: f32, up: f32) {
        let k = (1.0 - more2::kb_resist(self).unwrap_or(self.def().kb_resist)).max(0.0);
        if k <= 0.0 || self.hang.is_some() || self.stand.is_some() || self.def().vehicle.is_some() {
            return;
        }
        self.vel = [self.vel[0] / 2.0 + x * 0.4 * k, (self.vel[1] / 2.0 + up * 1.2 * k).min(up), self.vel[2] / 2.0 + z * 0.4 * k];
    }
    /// 重ねての吹き飛びで、上向きも「今の半分＋up」（0.4 まで）にするもの（ノックバックのエンチャント）。
    pub fn knock_up(&mut self, dir: [f32; 2], power: f32, up: f32) {
        let d = self.def();
        if self.dead.is_some() || self.stand.is_some() || self.hang.is_some() || d.vehicle.is_some() {
            return;
        }
        let l = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        let (dx, dz) = if l > 1e-3 { (dir[0] / l, dir[1] / l) } else { (0.0, 0.0) };
        let k = (1.0 - more2::kb_resist(self).unwrap_or(d.kb_resist)).max(0.0);
        self.vel[0] = self.vel[0] / 2.0 + dx * power * k;
        self.vel[2] = self.vel[2] / 2.0 + dz * power * k;
        if self.vel[1] > 0.0 {
            self.vel[1] = (self.vel[1] / 2.0 + up * k).min(0.4);
        }
        self.ai.stun = 10;
    }
    /// 傷つけられて怒る・逃げる（ai::on_hurt）。狙い始めたら mob.warning（BDS 1.26.70.3: ハスク・クモ・ハチ・アイアンゴーレム。目の高さ）。
    pub fn anger(&mut self, by: Option<ConnId>, rng: &mut Rng, out: &mut Outbox) {
        // アイアンゴーレムは、怒っている相手を別に覚えている（golem.rs）
        let aimed = |m: &Mob| m.aim().is_some();
        let had = aimed(self);
        let was = (self.ai.target, self.ai.angry_until, self.ai.x.grudge, self.ai.x.pig);
        ai::on_hurt(self, by, rng);
        // 狙えない人（クリエイティブなど）が傷つけても、狙わず、mob.warning も鳴らさない（BDS 1.26.70.3 12/24 bp/KaroSn1: クリエイティブの人が
        // 傷つけた 82 種で、鳴らしたのはウォーデンと行商人〔と、つないだラマ。more.rs〕だけ。逃げる動物は逃げる）。倒れる一撃では全種が鳴らす。
        // 前は 40 種ほどが鳴らして、1 tick だけ狙っていた
        let mut by = by;
        if let (Some(p), true) = (by, self.health > 0.0) {
            if !huntable(p) {
                (self.ai.target, self.ai.angry_until, self.ai.x.grudge, self.ai.x.pig) = was;
                by = None;
                if self.def().special == newmob::Special::Warden {
                    self.ai.x.anger.retain(|a| a.0 != p);
                    send_to(out, &self.viewers, &voice(self, "mob.warning"));
                }
            }
        }
        // 人に倒されたモブは、どの種類でも倒した人を狙った形になる（BDS 1.26.70.3: ブタ・パンダ・オオカミなど、一撃で倒すと
        // 死んだ知らせのあとに SetActorData 6 = 倒した人と mob.warning。落ちる・/damage で倒れたときは無い。牛・羊は殴られただけでは狙わない）
        let d = self.def();
        if let (Some(p), true) = (by, self.health <= 0.0 && !aimed(self) && self.stand.is_none() && self.hang.is_none() && d.vehicle.is_none() && d.id != npc::ID) {
            self.ai.target = Some(p);
        }
        // アイアンゴーレムは、自分を傷つけた人にやり返す（BDS 1.26.70.3: 矢でも雪玉でも mob.warning。12/10 までは村人を殴った人だけだった）。
        // 人が作ったゴーレム（build.rs）は人にやり返さない
        if let (true, Some(p)) = (self.def().id == "minecraft:iron_golem" && !self.player_made, by) {
            self.ai.x.owner = Some(p);
            // 自分を傷つけた人は、64 より離れるまで忘れない（12/24 bp/KaroTg1: 壁で隠れて 860 tick でも狙ったまま・離れると 64.5 で忘れた。
            // iron_golem.json は hurt_by_target だけで怒りの長さは無く、follow_range 64）
            self.ai.x.until = u64::MAX;
            self.ai.x.prey = None;
        }
        // 倒れる一撃でも鳴らす（BDS 1.26.70.3: ゾンビピグリン・オオカミ・ゴーレム・ハチ・パンダ・ラマ・シロクマを一撃で倒すと、
        // 死んだ知らせのあとに mob.warning が 1 回。反撃はしない）
        if !had && aimed(self) && self.dead.is_none() {
            send_to(out, &self.viewers, &said(self, if self.is_baby() { "mob.warning.baby" } else { "mob.warning" }, self.eye()));
        }
        // 倒れたモブは tick で回らないので、ここで知らせる
        self.sync_aim(out);
    }
    /// 狙っている人（アイアンゴーレムは怒っている相手を別に覚えている。golem.rs）
    pub(crate) fn aim(&self) -> Option<ConnId> {
        self.ai.target.or(if self.def().id == "minecraft:iron_golem" && self.ai.x.until > self.age { self.ai.x.owner } else { None })
    }
    /// 狙う相手が変わったら SetActorData の Target（6）だけを送る（BDS 1.26.70.3: 狙うと 6 = 相手の id、やめると 6 = 0。ほかの値は付けない。
    /// 相手がモブでも同じ〔12/24 bp/KaroAim1〕。前は人だけで、モブを狙っている間は 0 のままだった）
    fn sync_aim(&mut self, out: &mut Outbox) {
        let aim = self.aim().or_else(|| self.ai.x.prey.map(mobfight::id_of));
        if aim == self.sent_aim || self.stand.is_some() || self.hang.is_some() {
            return;
        }
        self.sent_aim = aim;
        // ガーディアンのレーザーも 6 を使う（guardian.rs が送る）
        if self.def().special == newmob::Special::Guardian || self.beam_uid_set() {
            return;
        }
        let person = |p: ConnId| AIM_RIDS.lock().ok().and_then(|r| r.iter().find(|x| x.0 == p).map(|x| x.1));
        let uid = aim.and_then(|p| mobfight::mob_of(p).or_else(|| person(p))).unwrap_or(0) as i64;
        let p = packet(39, |w| {
            w.varu64(self.rid);
            w.varu32(1);
            w.varu32(6).varu32(7).u8(7);
            w.vari64(uid);
            w.varu32(0);
            w.varu32(0);
            w.varu64(0);
        });
        send_to(out, &self.viewers, &p);
    }
    fn beam_uid_set(&self) -> bool {
        self.def().custom.is_some() && self.ai.x.beam_uid != 0
    }
}

/// 人の接続・runtime id（狙う相手の知らせ用）・モブが狙えるか（PlayerView::targetable）。tick のはじめに作り直す
static AIM_RIDS: std::sync::Mutex<Vec<(ConnId, u64, bool)>> = std::sync::Mutex::new(Vec::new());

/// モブが狙える人か（クリエイティブ・スペクテイター・倒れた人は狙えない）。まだ一覧に無い人（入ったばかり）は狙えることにする
pub(super) fn huntable(p: ConnId) -> bool {
    AIM_RIDS.lock().ok().and_then(|r| r.iter().find(|x| x.0 == p).map(|x| x.2)).unwrap_or(true)
}

/// モブがサボテンで傷を受けるか。BDS 1.26.70.3 で測った（12/21。サボテンの上にブロックを置いてからサボテンを置き、ニワトリを入れた）:
/// - 乗っている面が サボテンの上 +0（サボテンの真上・感圧板・雪 1〜4 層）・+0.0625（カーペット）・+0.125（空のコンポスター）・
///   +0.1875（中身 1 のコンポスター）なら傷を受け、+0.3125（大釜・中身 2）・+0.375（日照センサー）・+0.4375（中身 3）なら受けない
/// - なので「足もと −0.2 のマス」（Java の getOnPos と同じ 0.2）で見る。体の箱がかかるマス（横から触れる）も傷
/// （上にブロックを置くと BDS ではサボテンが壊れるが、先に置いたブロックの下にサボテンを置くと残る＝アルマジロ式の装置）
fn cactus_touch(terrain: &mut Terrain, shared: &Shared, pos: [f32; 3], width: f32, height: f32) -> bool {
    let mut is = |q: [i32; 3]| matches!(shared.body.kinds.get(&terrain.block(shared, q)), Some(crate::game::survival::Kind::Cactus));
    let under = [pos[0].floor() as i32, (pos[1] - 0.2).floor() as i32, pos[2].floor() as i32];
    if is(under) {
        return true;
    }
    cactus_cells(pos, width, height).into_iter().any(&mut is)
}

/// 体の箱（半幅 width/2・高さ height）がかかるマス（箱を 0.001 だけ縮める。サボテンの当たり判定は横に 1/16 細いので、押し付けられると隣のマスに入る）
fn cactus_cells(pos: [f32; 3], width: f32, height: f32) -> Vec<[i32; 3]> {
    let hw = width * 0.5 - 0.001;
    let mut v = vec![];
    for x in (pos[0] - hw).floor() as i32..=(pos[0] + hw).floor() as i32 {
        for z in (pos[2] - hw).floor() as i32..=(pos[2] + hw).floor() as i32 {
            for y in (pos[1] + 0.001).floor() as i32..=(pos[1] + height - 0.001).floor() as i32 {
                v.push([x, y, z]);
            }
        }
    }
    v
}

/// 傷の出来事（2）の data = 傷の種類の番号（統合版の ActorDamageCause）。
/// BDS で見たのは 殴る 2（12/8）と 日光で燃える 7（12/10 ゾンビ馬）。ほかは番号の表から。
fn cause_id(cause: &str) -> i32 {
    match cause {
        "contact" | "cactus" | "sweet_berry" => 1,
        "entity_attack" | "thorns_attack" => 2,
        // ウィンドチャージがじかに当たった傷も 3（BDS 1.26.70.3）
        "projectile" | "wind_charge" => 3,
        "suffocation" => 4,
        "fall" => 5,
        "fire" => 6,
        "fire_tick" => 7,
        "lava" => 8,
        "drowning" => 9,
        "block_explosion" => 10,
        "entity_explosion" => 11,
        "void" => 12,
        "magic" => 14,
        "wither" => 15,
        "anvil" => 17,
        "thorns" => 18,
        "falling_block" => 19,
        "magma" => 22,
        "fireworks" => 23,
        "lightning" => 24,
        "freezing" => 27,
        "stalactite" => 28,
        "stalagmite" => 29,
        "ram_attack" => 30,
        "sonic_boom" => 31,
        "campfire" => 32,
        "soul_campfire" => 33,
        "mace_smash" => 34,
        // /damage の種類なし（BDS 1.26.70.3: -1）
        "none" => -1,
        _ => 0,
    }
}

/// 倒れたモブの経験値の目安（スカルクカタリストが広げる量。プレイヤーが倒したときだけ）
fn death_xp(m: &Mob) -> i32 {
    if m.last_player_hit.is_some_and(|(_, at, _)| m.age < at + 100) && m.is_baby() && more::zombie_family(&m.def().id) {
        12
    } else if m.last_player_hit.is_some_and(|(_, at, _)| m.age < at + 100) && !m.is_baby() {
        m.def().xp.1
    } else {
        0
    }
}

/// 倒れたモブの物を足元 at へ出す。横はでたらめに ±0.1・上へ 0.2（落ちている物の位置は箱の真ん中）
fn spill(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, at: [f32; 3], st: Stack, rng: &mut Rng) {
    let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
    ents.spawn_item(shared, sessions, out, st, [at[0], at[1] + crate::game::entities::ITEM_HALF, at[2]], v, 10);
}

/// 倒れた次の tick: くじで決めた物を出す。所は、最後の一撃で飛ばされて 1 tick 動いた先の足元の 0.05 下（BDS 1.26.70.3 12/25 bp/KaroTr13:
/// 殴ると横 0.4・上 0.35、飛ばされない倒し方と、飛ばされないゴーレムでは真下 0.05。壁があれば壁で止まる: bp/KaroTr8）
#[allow(clippy::too_many_arguments)]
fn drop_due(m: &mut Mob, t: &mut physics::Terrain, buf: &mut Vec<[f32; 6]>, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let (bw, bh) = body_box(m);
    let to = if m.def().collide { physics::move_box(t, shared, m.pos, bw, bh, m.vel, buf, m.on_ground).pos } else { m.pos };
    for st in std::mem::take(&mut m.loot_due) {
        spill(ents, shared, sessions, out, [to[0], to[1] - 0.05, to[2]], st, rng);
    }
}

/// 死んだモブの後始末（倒れる・ドロップ・経験値）。
fn on_death(m: &mut Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    // スクリプトの entityDie（src/script/events.rs）
    if crate::script::active() {
        crate::script::events::mob_died(m);
    }
    if m.stand.is_some() {
        armor_stand::on_death(m, shared, ents, sessions, out, rng);
        return;
    }
    // 独自モブの on_death・ボスバー（custom_ai.rs）
    if m.def().bpx.is_some() {
        custom_ai::died(m, shared, rng);
        custom_ai::hide_boss(m, out);
    }
    if m.hang.is_some() {
        hanging::on_death(m, shared, ents, sessions, out, rng);
        return;
    }
    let d = m.def();
    m.dead = Some(0);
    // 乗り物は倒れる出来事を出さない（BDS 1.26.70.3: 壊れたら消えるだけ）
    if d.vehicle.is_none() {
        send_to(out, &m.viewers, &pk::actor_event(m.rid, 3, 0));
    }
    // ウィザー: ボスバーを下ろして倒した音。ウィザーで死んだモブはウィザーローズ（wither.rs）
    if d.id == wither::ID {
        wither::died(m, sessions, out);
    }
    wither::rose(m, shared, ents, sessions, out);
    // 行商人のラマを放す・硫黄キューブが分かれる（more.rs）
    more::on_death(m);
    // 倒した人（5 秒以内に傷を与えた人）。統合版:
    // - その人がワールドのどこかに入っていれば人が倒したことになる（wiki Mob grinder: 動かされたトライデントの当たりは、何時間後でも・近くに
    //   いなくても投げた人の当たり。経験値と人が倒したときの落とし物は、投げた人がワールドのどこかに読み込まれている間だけ）
    // - ドロップ増加は、倒れたときにその人が手に持っている物のもの（何で倒しても効く。トライデントの罠は剣のドロップ増加で使う）。
    //   12/16 まで、投げ物はその物（トライデント・弓）のドロップ増加で、トライデントの罠では効かなかった
    let by_player = m.last_player_hit.filter(|(_, at, _)| m.age < at + 100).and_then(|(p, at, _)| {
        let s = sessions.get(&p)?;
        let looting = s.inv.held().map(|h| crate::game::enchant::level(h, 14)).unwrap_or(0);
        Some((p, at, looting))
    });
    if dbg() {
        eprintln!("モブ: {} {} が死んだ（プレイヤー {:?}）", d.id, m.rid, by_player.map(|x| x.0));
    }
    let rules = &shared.body.gamerules;
    // 持ち物（チェスト付きボート・ロバのチェスト）。行動パックの private な持ち物は落とさない（bp_gear.rs）
    bp_gear::drop_private(m);
    if d.id == piglin::ID {
        piglin::died(m);
    }
    ride::drop_contents(m, shared, ents, sessions, out);
    // 乗り物はその物を落としてすぐ消える
    if let Some(item) = ride::vehicle_drop(m) {
        m.dead = Some(19);
        // /kill のボートは何も落とさない（トロッコは落とす。BDS 1.26.70.3 で測った。/damage ならボートも落とす）
        if (m.cmd_killed && d.vehicle == Some(defs::VehicleKind::Boat)) || m.no_drop || !shared.body.gamerules.bool("doentitydrops") {
            return;
        }
        if let Some(info) = shared.tables.by_name(&item) {
            let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            // 出る所は位置の 0.125 上（地面のボートなら床 +0.5・トロッコなら +0.475）、横はでたらめに ±0.1（BDS 1.26.70.3 で 5 回見た）
            let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
            ents.spawn_item(shared, sessions, out, st, [m.pos[0], m.pos[1] + 0.125, m.pos[2]], v, 10);
        }
        return;
    }
    if life::unleash(m, out) {
        life::drop_lead(ents, shared, sessions, out, m.center());
    }
    if m.saddled {
        if let Some(info) = shared.tables.by_name("minecraft:saddle") {
            let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            ents.spawn_item(shared, sessions, out, st, m.center(), [0.0, 0.2, 0.0], 10);
        }
    }
    // エンダーマンが持っていたブロック
    if let Some(b) = m.carried.take() {
        if let Some(st) = carried_stack(shared, b) {
            ents.spawn_item(shared, sessions, out, st, m.center(), [0.0, 0.2, 0.0], 10);
        }
    }
    // 子供のゾンビの仲間は大人と同じ物を落とし、経験値は 12（zombie_baby の experience_reward）
    let zbaby = m.is_baby() && more::zombie_family(&d.id);
    // 装備の数（経験値の加点。落とす処理が取り出す前に数える）。手の物は数えない
    // （BDS 1.26.70.3: 弓を持つスケルトン・ストレイ、剣を持つヴェックスはちょうど 5。12/10 mobdrops.py xp）
    let equip_n = m.gear.as_ref().map(|g| g.armor.iter().filter(|a| a.is_some()).count()).unwrap_or(0);
    if m.is_baby() && !zbaby {
        // 子供は何も落とさない（ピグリンの子が拾って身に着けた物だけ落とす: BDS 1.26.70.3）
        if d.id == piglin::ID && rules.bool("domobloot") {
            for st in gear::picked_drops(m) {
                spill(ents, shared, sessions, out, m.pos, st, rng);
            }
        }
        return;
    }
    if rules.bool("domobloot") {
        let ctx = defs::LootCtx { killed_by_player: by_player.is_some(), looting: by_player.map(|x| x.2).unwrap_or(0), on_fire: m.fire_ticks > 0, color: m.color, difficulty: shared.body.difficulty(), luck: 0 };
        let table = if m.sheared { d.sheared_loot.as_ref().or(d.loot.as_ref()) } else { d.loot.as_ref() };
        let by = m.last_mob_hit.filter(|h| m.age < h.2 + 100 && by_player.is_none());
        defs::KILL.with(|k| {
            *k.borrow_mut() = defs::Kill { by: by.map_or("", |h| h.0), proj: if by_player.is_some() && m.last_fireball != 0 && m.age <= m.last_fireball + 2 { "minecraft:fireball" } else { "" }, vehicle: m.mount_kind, pet: by.is_some_and(|h| h.1), baby: m.is_baby() }
        });
        let mut drops = table.map(|t| tables().roll(t, &ctx, &shared.tables, rng)).unwrap_or_default();
        defs::KILL.with(|k| *k.borrow_mut() = defs::Kill::default());
        if let Some(i) = head_of(&d.id).filter(|_| m.head_drop).and_then(|n| shared.tables.by_name(n)) {
            drops.push(Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
        }
        // 手の物・防具（場所ごとの確率・拾った物は必ず。gear.rs）は、倒れた tick に足元へ。くじの物は次の tick に、飛ばされた先の足元へ
        // （BDS 1.26.70.3 12/25 bp/KaroTr13: スケルトン・ウィザースケルトン・ブレイズ・牛・ゴーレム・クモを殴る・傷だけ・/kill で倒した。
        // 前はどれも倒れた tick に体の真ん中へ出していて、0.8〜1.3 高かった）
        for st in gear::drops(m, by_player.is_some(), by_player.map(|x| x.2).unwrap_or(0), &shared.tables, rng) {
            spill(ents, shared, sessions, out, m.pos, st, rng);
        }
        if m.boss {
            // 体を別の所（dragon.rs など）が動かすものは、下の drop_due を通らない
            for st in drops {
                spill(ents, shared, sessions, out, m.pos, st, rng);
            }
        } else {
            m.loot_due = drops;
        }
    }
    // 経験値も domobloot が切れていれば出ない（BDS 1.26.70.3・12/25 par/bp/KaroMsA: ゾンビ・牛・ブレイズ・ウィッチ・ガーディアン・豚で 0 個）
    if by_player.is_some() && d.xp.1 > 0 && rules.bool("domobloot") {
        let mut xp = if zbaby { 12 } else { rng.range(d.xp.0, d.xp.1) };
        // 装備の数 × 1〜3（BDS の式: 5 + query.equipment_count * Math.Random(1,3)）
        if let Some((lo, hi)) = d.xp_equip {
            xp += equip_n as i32 * rng.range(lo, hi);
        }
        // 玉は、倒れた時ではなく体が消える時に出る（同じ試験: 9 種とも 21 tick 後。落とし物は倒れた時）。ウィザーは測っていないので前のまま
        if xp > 0 && d.id == wither::ID {
            ents.orbs.spawn(shared, sessions, out, m.center(), xp, rng);
        } else {
            m.xp_due = xp.max(0);
        }
    }
}

// ---- プレイヤーから ----

/// プレイヤーがモブを殴る（combat.rs と同じ計算: 武器 +1・力/弱体化・鋭さ/聖なる力/虫特効・クリティカル・ノックバック・火属性・耐久）。
#[allow(clippy::too_many_arguments)]
pub fn player_attack(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, attacker: ConnId, target: u64, click: Option<[f32; 3]>, out: &mut Outbox, rng: &mut Rng) {
    use crate::game::effects;
    use crate::game::survival;
    let Some(a) = sessions.get(&attacker) else { return };
    if a.dead || a.game_mode == 6 || a.permission == crate::config::Permission::Visitor || a.ability_denied(crate::proto::packets::ability::ATTACK_MOBS) {
        return;
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return };
    // 絵画・結び目（hanging.rs。届く距離・保護もそちらで見る）
    if m.hang.is_some() {
        hanging::attack(ents, sessions, shared, attacker, target, out, rng);
        return;
    }
    let d = m.def();
    // 届く距離（体の箱まで。サバイバル 6・クリエイティブ 8。ラグを見込んで広め）
    let eye = a.position;
    let (bw, bh) = m.size();
    let half = bw / 2.0;
    let c = [eye[0].clamp(m.pos[0] - half, m.pos[0] + half), eye[1].clamp(m.pos[1], m.pos[1] + bh), eye[2].clamp(m.pos[2] - half, m.pos[2] + half)];
    let dist = (0..3).map(|i| (eye[i] - c[i]).powi(2)).sum::<f32>().sqrt();
    if dist > if a.game_mode == 1 { 8.0 } else { 6.0 } {
        return;
    }
    // 防具立ては 2 回殴ると壊れる（armor_stand.rs）
    if m.stand.is_some() {
        armor_stand::attack(ents, sessions, shared, attacker, target, out, rng);
        return;
    }
    // 死んで倒れていく間の体を叩いても何も起きない（BDS 1.26.70.3 12/23: 出来事は出ず、剣・斧・クワ・シャベル・メイスの傷みも増えない。
    // 前は傷だけ入らず、手の物が 1 回ごとに傷んでいた）
    if m.dead.is_some() {
        return;
    }
    let held = a.inv.held().cloned();
    let info = held.as_ref().and_then(|h| shared.tables.info(h.id));
    let fx = &a.body.effects;
    let ench = held.as_ref().map(survival::enchantments).unwrap_or_default();
    let lvl = |id: i32| ench.iter().find(|e| e.0 == id).map(|e| e.1).unwrap_or(0);
    // 攻撃力・鋭さ・聖なる力・虫特効・力・弱体化は combat.rs（BDS で測った式）
    // ゾンビピグリンにもアンデッド特効は効く（BDS 1.26.70.3 12/23・bp/KaroRgD: 特効 V のダイヤの剣で 12 体とも 19.68・特効なしは 7.872。
    // 12/22 に「V でも 7.872＝効かない」としたのは測り違い）
    let mut dmg = crate::game::combat::melee_damage(a, info, &ench, crate::game::combat::Target::Mob { undead: d.undead, arthropod: d.arthropod });
    let critical = crate::game::spear::override_damage().is_none() && a.falling() && !a.body.sprinting && !a.body.flying && !fx.has(effects::SLOW_FALLING) && !fx.has(effects::BLINDNESS);
    if critical {
        dmg *= 1.5;
    }
    // エンダードラゴン: 頭はそのまま、ほかの部位は 1/4 + 1（dragon.rs）
    if m.boss {
        dmg = dragon::part_damage(m, dmg, click.map(|c| if c.iter().any(|v| v.abs() > 24.0) { c } else { [m.pos[0] + c[0], m.pos[1] + c[1], m.pos[2] + c[2]] }));
    }
    let hit = Hit { player: Some((attacker, lvl(14))), fire: false, from: Some(eye), kb: 0.0, cause: "entity_attack" };
    // ガーディアンのトゲは殴られる前に止まっていたか（殴られて飛ばされると動いてしまう）
    let still_spikes = guardian::thorns(m);
    // karo の entityDamage の殴った物・クリティカル（script/kevents_dmg.rs）
    crate::script::kevents_dmg::hit(target, || crate::script::events::idesc(shared, held.as_ref()), critical);
    let dealt = survival::with_breach(lvl(40), || m.hurt(dmg, &hit, out));
    let (tpos, tground) = (m.pos, m.on_ground);
    if a.game_mode == 1 {
        creative_break(m);
    }
    if dbg() {
        eprintln!("モブ: {} が {} {} を殴る {dmg:.1} → {dealt:.1} 残り {:.1}", a.identity.display_name, d.id, target, m.health);
    }
    if dealt > 0.0 {
        // ノックバックのエンチャント: ふつうの吹き飛び（0.4/0.4）のあと、もう 1 回 横 0.46×段・上 0.138×段 が重なる
        // （BDS 1.26.70.3 の tick ごとの位置: I は横 0.66 上 0.338・II は横 1.12 上 0.40。12/10 までは横 0.4+0.5×段・上 0.4 で、I が 0.90 と強すぎた）
        if lvl(12) > 0 {
            m.knock_up([m.pos[0] - eye[0], m.pos[2] - eye[2]], 0.46 * lvl(12) as f32, 0.138 * lvl(12) as f32);
        }
        // 走りながら殴る: 殴った人の向きへもう 1 回 横 0.4・上 0.12（BDS 1.26.70.3 12/22: 横 0.6・上 0.32。人どうしは combat.rs の knockback と同じ）
        if a.body.sprinting && crate::game::spear::override_damage().is_none() {
            let y = a.yaw.to_radians();
            m.knock_up([-y.sin(), y.cos()], 0.4, 0.12);
        }
        if lvl(13) > 0 {
            m.fire_ticks = m.fire_ticks.max(80 * lvl(13));
            m.meta_dirty = true;
        }
        if critical {
            send_to(out, &m.viewers, &pk::animate(4, target, 55.0));
        }
        // 怒る・逃げる。殴られて相手を狙い始めたら mob.warning（BDS 1.26.70.3: ハスク・クモ・ハチ・アイアンゴーレム。目の高さ）
        m.anger(Some(attacker), rng, out);
        // 村人の噂（小さい悪評）・近くのアイアンゴーレムが怒る・飼っているオオカミが一緒に戦う（tame.rs）
        tame::owner_attacked(attacker, target);
        vlife::on_player_hit(m, a);
        if m.vl.is_some() && matches!(a.game_mode, 0 | 2) {
            golem::player_hit_villager(attacker, m.pos, m.dim);
        }
    }
    let spikes = if dealt > 0.0 { still_spikes } else { 0.0 };
    let mob_name = format!("%entity.{}.name", d.id.trim_start_matches("minecraft:"));
    let agm = a.game_mode;
    let hit = if crate::script::events::item_dd_on() { crate::script::events::mdesc(m) } else { serde_json::Value::Null };
    // メイスの落下攻撃: 音とまわりの吹き飛び（落ちた高さを戻す前に。combat.rs）
    let smashed = dealt > 0.0 && held.as_ref().is_some_and(|h| shared.tables.name(h.id) == "minecraft:mace") && crate::game::combat::smash_bonus(&sessions[&attacker], 0) > 0.0;
    if smashed {
        crate::game::combat::smash_area(sessions, Some(&mut ents.mobs), shared, attacker, target, tpos, tground, out);
    }
    let a = sessions.get_mut(&attacker).unwrap();
    if dealt > 0.0 {
        survival::exhaust(a, shared, crate::game::bp::entity::player_vals().ex.attack);
        // メイスの落下攻撃のあと（落ちた距離を戻す・ウィンドバースト。combat.rs）
        if smashed {
            crate::game::combat::after_smash(a, lvl(38));
        }
    }
    // ガーディアンのトゲ（guardian.rs）
    if spikes > 0.0 {
        survival::hurt(a, shared, spikes, survival::Source { key: "death.attack.thorns", armour: true, resistance: true, fire: false, attacker: Some(mob_name) });
    }
    // （乗り物を殴っても武器は傷む。BDS 1.26.70.3: 鉄の剣でボート・トロッコを壊すと 1、木のシャベルで殴ると 2）
    if matches!(agm, 0 | 2) {
        survival::wear_on_hit(a, shared, held, info, hit);
    }
}

/// 入れ物の付いた乗り物の、クライアントへ知らせる (入れ物の種類, 枠の数)。BDS 1.26.70.3 の AddActor の 44・45（12/23 に撮った）
fn vehicle_box(id: &str) -> Option<(u8, i32)> {
    Some(match id {
        "minecraft:chest_minecart" => (10, 27),
        "minecraft:hopper_minecart" => (11, 5),
        "minecraft:chest_boat" => (34, 27),
        _ => return None,
    })
}

/// 触るボタンの文字（Interact の MouseOverEntity → 自分の SetActorData 100）。空なら触れない相手。
/// 統合版のクライアントはこの文字が空のあいだ、相手に「触る」を送らない（12/13 Earth: ランク測定機・NPC に触れなかった。
/// BDS 1.26.70.3 は NPC に合わせると action.interact.talk、外すと空を送る。KDS は Interact の 4 を読み捨てていた）。
/// 独自・行動パックの interact / rideable は custom_ai::interact_text_of。そのほかのバニラの物は種類で決める（文字は推測）
pub fn interact_text(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, rng: &mut Rng) -> String {
    let Some(m) = ents.mobs.list.get(&target) else { return String::new() };
    if m.dead.is_some() {
        return String::new();
    }
    if let Some(t) = custom_ai::interact_text_of(ents, sessions, shared, id, target, rng) {
        return t;
    }
    let Some(m) = ents.mobs.list.get(&target) else { return String::new() };
    let d = m.def();
    let held_item = sessions.get(&id).and_then(|s| s.inv.held());
    let held = held_item.is_some();
    if let Some(t) = life::leash_text(m, id, held_item.map(|h| shared.tables.name(h.id))) {
        return t.into();
    }
    match d.id.as_str() {
        "minecraft:npc" => sessions.get(&id).map(npc::interact_text).unwrap_or("action.interact.talk").into(),
        "minecraft:villager" | "minecraft:villager_v2" | "minecraft:wandering_trader" => "action.interact.trade".into(),
        "minecraft:armor_stand" => "action.interact.armorstand.equip".into(),
        // チェスト付き・ホッパー付きトロッコは箱を開く（BDS 1.26.70.3 に Interact 4 で名指しすると action.interact.opencontainer。
        // チェスト付きボートは action.interact.ride.boat で、下の乗り物と同じ。12/18 gt-join の !hover で撮った）
        "minecraft:chest_minecart" | "minecraft:hopper_minecart" => "action.interact.opencontainer".into(),
        // 「点火する」（creeper.json・tnt_minecart.json の interact_text）。TNT 付きトロッコには乗れない
        "minecraft:creeper" if !m.ai.lit && held_item.is_some_and(|h| shared.tables.name(h.id) == "minecraft:flint_and_steel") => "action.interact.creeper".into(),
        "minecraft:tnt_minecart" => {
            let light = held_item.is_some_and(|h| {
                matches!(shared.tables.name(h.id), "minecraft:flint_and_steel" | "minecraft:fire_charge") || crate::game::survival::enchantments(h).iter().any(|e| e.0 == 13)
            });
            if light && m.ai.fuse < 0 && tnt::ignites(shared) { "action.interact.creeper".into() } else { String::new() }
        }
        _ if d.vehicle.is_some() && m.rider.is_none() => {
            if d.id.contains("minecart") { "action.interact.ride.minecart".into() } else { "action.interact.ride.boat".into() }
        }
        // 手に物があれば何かに使えるかもしれない（餌・バケツ・ハサミ・名札・リードなど。触って何も起きなければそれでよい）
        _ if held => "action.interact.use".into(),
        _ => String::new(),
    }
}

/// 視線の先のエンティティ（触るボタンの文字を決める相手）。0 = 無し。
/// 統合版 1.26.70 以降の本物のクライアントは、Interact 4（InteractUpdate）の相手をいつも 0 で送ってくる（12/18 Earth の
/// 触る記録: 11 人・数百件がすべて 0）。BDS 1.26.70.3 は名指しの相手に文字を返し、0 には空を返すだけなので（gt-join の
/// !hover で確かめた）、KDS では誰にも文字が付かず、クライアントは独自エンティティ（行動パックの minecraft:interact）に
/// 触る（ItemUseOnEntity の Interact）を送らなかった（#1576/#1578 ダンジョンの帰還ゲート mc:gate_exit）。
/// そこで目の位置から向き（Session::pick_angles）へ線を引き、当たる箱（体の箱と custom_hit_test。anticheat/combat.rs の
/// target_box）のいちばん近いものを選ぶ。届く距離は 6（クリエイティブの届く距離。実際に触れるかはクライアントが自分で決める）。
/// 乗っている物（箱の中に目がある）は選ばない。
/// 目が箱の中にある相手（ray_aabb が 0 を返す）も選ぶ。前は 0 を外していて、帰還ゲート mc:gate_exit（custom_hit_test 2×2・高さ 2）の
/// 中に立つと（目の高さ 1.62 が箱に入る）ボタンの文字が付かず、触れなかった（12/19 #1591 ダンジョン3 入口 124931.5,-47,177155.5 の
/// ゲートの 0.3〜0.8 ブロック内で 3 回入り直して出られなかった。クライアントは箱の中からでも相手を選んでいて、画面に「叩く」が出ていた）。
/// 箱の中の相手が複数あるときは、中心がいちばん近いものを先にする。
/// 近い順に全部返す: いちばん近い相手に付ける文字が無い（飾りの実体と重なっている など）ときは、次の相手の文字を使う（players.rs。
/// 前は 1 つだけ選んでいて、文字の無い実体に重なると、奥のトロッコなどにも触れなくなった）
pub fn pick_entities(ents: &Entities, sessions: &HashMap<ConnId, Session>, id: ConnId) -> Vec<u64> {
    const REACH: f32 = 6.0;
    let Some(s) = sessions.get(&id) else { return vec![] };
    if s.dead || s.game_mode == 6 {
        return vec![];
    }
    let eye = s.position;
    let (pitch, yaw) = s.pick_angles();
    let dir = crate::game::anticheat::look_dir(yaw, pitch);
    // (箱の外か, 近さ, 相手)
    let mut hits: Vec<(bool, f32, u64)> = vec![];
    for (&rid, m) in ents.mobs.list.iter() {
        if m.dim != s.dim || m.dead.is_some() {
            continue;
        }
        let (dx, dz) = (m.pos[0] - eye[0], m.pos[2] - eye[2]);
        // 箱の大きなもの（Earth のゲートは高さ 36・幅 10 ほど）も入るよう、横 24 以内を見る
        if dx * dx + dz * dz > 24.0 * 24.0 || m.people().any(|x| x.0 == id) {
            continue;
        }
        let Some((min, max, _)) = crate::game::anticheat::combat::target_box(sessions, ents, rid) else { continue };
        if let Some(t) = crate::game::anticheat::ray_aabb(eye, dir, min, max) {
            if t <= 0.0 {
                let c = [(min[0] + max[0]) / 2.0 - eye[0], (min[1] + max[1]) / 2.0 - eye[1], (min[2] + max[2]) / 2.0 - eye[2]];
                let d2 = c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
                hits.push((false, d2, rid));
            } else if t < REACH {
                hits.push((true, t, rid));
            }
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    hits.into_iter().map(|h| h.2).collect()
}

/// プレイヤーがモブに触る（life.rs: 毛刈り・乳しぼり・染める・名札・リード・鞍・餌 → trade.rs: 村人と取引 → ride.rs: 乗る）。
pub fn player_interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, click: Option<[f32; 3]>, out: &mut Outbox, rng: &mut Rng) -> bool {
    if !sessions.get(&id).is_some_and(|s| !s.dead && s.game_mode != 6) {
        return false;
    }
    if !ents.mobs.has(target) {
        // 人に触った: ここでする事は無い（スクリプトへは players.rs が知らせる）。人でもなければ、クライアントにだけ残っている実体（番号が古い）
        if !sessions.values().any(|s| s.runtime_id == target) {
            eprintln!("触る: {} が触った相手 {target} がいない", sessions[&id].identity.display_name);
        }
        return false;
    }
    // クッションに座る（BDS 1.26.70.3: mount の音とつながり。座っている間にもう一度触っても何も起きない）
    if ents.mobs.list.get(&target).is_some_and(|m| matches!(m.hang.as_deref(), Some(hanging::Hang::Cushion { .. }))) {
        if ride::mount(ents, sessions, id, target, out, rng) {
            if let Some(m) = ents.mobs.list.get(&target) {
                let snd = mob_sound("mount", m.pos, hanging::CUSHION);
                let mut to: Vec<ConnId> = m.viewers.iter().copied().collect();
                if !to.contains(&id) {
                    to.push(id);
                }
                for v in to {
                    out.push(v, snd.clone());
                }
            }
        }
        return true;
    }
    // 絵画・結び目（hanging.rs）
    if ents.mobs.list.get(&target).is_some_and(|m| m.hang.is_some()) {
        hanging::interact(ents, sessions, shared, id, target, out);
        return true;
    }
    // 防具立て: 着せる・取る・姿勢（名札だけ life.rs）
    if ents.mobs.list.get(&target).is_some_and(|m| m.stand.is_some()) {
        if !armor_stand::interact(ents, sessions, shared, id, target, click, out) {
            life::interact(ents, sessions, shared, id, target, out, rng);
        }
        return true;
    }
    // NPC: 会話・編集の画面（npc.rs。BDS 1.26.70.3 はクリエイティブでもサバイバルでも NpcDialogue open を送る）
    if ents.mobs.list.get(&target).is_some_and(|m| m.def().id == npc::ID) {
        npc::interact(ents, sessions, id, target, out);
        return true;
    }
    // 眠っている村人に触る: 起きるだけ（取引の画面は開かない。BDS 1.26.70.3。vlife.rs）
    if ents.mobs.list.get_mut(&target).is_some_and(vlife::wake) {
        return true;
    }
    // リードでつなぐ・素手で外す（アレイ・馬なども、ほかの触り方より先。life.rs）
    if life::leash_interact(ents, sessions, shared, id, target, false, out) {
        return true;
    }
    // しゃがんで馬の仲間に触る: 鞍・チェストを持っていても、付けずに持ち物の画面を開く（ride.rs）
    if ride::sneak_open(ents, sessions, shared, id, target, out) {
        return true;
    }
    if life::egg_interact(ents, sessions, shared, id, target, out) {
        return true;
    }
    if newmob::interact(ents, sessions, shared, id, target, out) {
        return true;
    }
    if custom_ai::interact(ents, sessions, shared, id, target, out, rng) {
        return true;
    }
    if villager::interact(ents, sessions, shared, id, target, out, rng) {
        return true;
    }
    // ピグリンに金の延べ棒（barter.rs）
    if barter::interact(ents, sessions, shared, id, target, out) {
        return true;
    }
    if life::interact(ents, sessions, shared, id, target, out, rng) {
        return true;
    }
    if ride::interact_inventory(ents, sessions, shared, id, target, out) {
        return true;
    }
    if open_trade(ents, sessions, shared, id, target, out, rng) {
        return true;
    }
    // 取引の無い村人（職なし・ニート・子供）: 何も起きない（BDS 1.26.70.3 12/23・par/OpVa。haggle は画面が開いたときの声だった）
    if let Some(m) = ents.mobs.list.get(&target) {
        let d = m.def();
        if !d.professions.is_empty() && d.id != "minecraft:wandering_trader" && m.dead.is_none() {
            return false;
        }
    }
    // 野生の馬・ラマに食べ物や鞍（ride.rs。乗らない）
    if ride::feed_wild(ents, sessions, shared, id, target, out) {
        return true;
    }
    // 餌・鞍などが効かなかった物で触ったら、リードが外れる
    if life::leash_interact(ents, sessions, shared, id, target, true, out) {
        return true;
    }
    if ride::mount(ents, sessions, id, target, out, rng) {
        // 乗った音（BDS 1.26.70.3: mount。乗り物の音として）。ハッピーガストは足もとからで、1 人目の時は、ゴーグルを下ろす音（attach）も続く
        // （12/23 par/bp/KaroGhA。on_passenger_mount）
        if let Some(m) = ents.mobs.list.get(&target) {
            let ghast = m.def().special == newmob::Special::HappyGhast;
            let mut snds = vec![if ghast { said(m, "mount", m.pos) } else { voice(m, "mount") }];
            if ghast && m.rider_count() == 1 {
                snds.push(said(m, "attach", m.pos));
            }
            let mut to: Vec<ConnId> = m.viewers.iter().copied().collect();
            if !to.contains(&id) {
                to.push(id);
            }
            for v in to {
                for snd in &snds {
                    out.push(v, snd.clone());
                }
            }
        }
        return true;
    }
    false
}

/// 行動パックのモブの trade_table・economy_trade_table（今の component_groups のもの）
fn custom_trade(d: &MobDef) -> Option<&crate::game::bp::entity::TradeComp> {
    d.custom?;
    d.bpx.as_deref()?.trade.as_ref()
}

/// 村人（と trade_table を持つ行動パックのモブ）に触る → 取引の画面（UpdateTrade）。
fn open_trade(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    let d = m.def();
    let custom = custom_trade(d);
    let (table_name, prof_name) = if let Some(t) = custom {
        if m.is_baby() || m.dead.is_some() {
            return false;
        }
        (t.table.clone(), t.name.clone())
    } else {
        // 行商人は職業の variant 0（村人の「無職」と同じ値）でも取引する
        let trader = d.id == "minecraft:wandering_trader";
        if d.professions.is_empty() || m.is_baby() || m.dead.is_some() || (!trader && !villager::employed(m.variant)) {
            return false;
        }
        let Some(prof) = d.professions.iter().find(|p| p.variant == m.variant) else { return false };
        (prof.table.clone(), prof.name.clone())
    };
    if m.trade.is_none() {
        let Some(table) = tables().trades.get(&table_name) else { return false };
        let mut cx = trade::Ctx::new(&shared.tables);
        cx.shared = Some(shared);
        cx.pos = m.pos;
        cx.dim = m.dim;
        cx.mark = m.mark;
        let offers = trade::generate(table, &mut cx, rng);
        if offers.is_empty() {
            return false;
        }
        // KARO_TRADE_EXP は試験用（初めから上の段まで開けておく）
        let exp = std::env::var("KARO_TRADE_EXP").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let need = if custom.is_some() { table.needs() } else { vec![] };
        m.trade = Some(Box::new(trade::TradeState { offers, exp, restocked: m.age, need }));
        // persist_trades（行動パック）・村人は取引を持ったら消えない
        if custom.is_none_or(|t| t.persist) {
            m.persistent = true;
        }
        m.meta_dirty = true;
    }
    if !crate::game::blocks::ready_screen_for(shared, sessions, id, out) {
        return true;
    }
    let st = m.trade.as_ref().unwrap();
    let name = m.name.clone().unwrap_or(prof_name);
    let Some(s) = sessions.get_mut(&id) else { return false };
    let window = shared.bw().lock().unwrap().window();
    // 値段はその人ごと（村の英雄の効果）
    let hero = s.body.effects.level(crate::game::effects::VILLAGE_HERO);
    let view = st.view(m.cure, hero);
    let nbt = trade::client_offers_nbt(st, m.cure, hero, &shared.tables, &shared.blocks);
    out.push(id, m.meta_packet(0));
    out.push(id, trade::update_trade(window, st.tier(), target as i64, s.runtime_id as i64, &name, &nbt));
    s.trading = Some(trade::OpenTrade { villager: target, window, offers: view, exp: st.exp });
    m.ai.goal = None;
    m.ai.look_at = Some(s.position);
    // 画面を開くたびの声（BDS 1.26.70.3 12/23・par/OpVa: 村人・行商人とも haggle。閉じるときは無し）
    let snd = voice(m, "haggle");
    send_to(out, &m.viewers, &snd);
    if dbg() {
        eprintln!("取引: {} が {} {target} と取引を開いた（{} 件・段 {}）", s.identity.display_name, d.id, st.offers.len(), st.tier());
    }
    true
}

/// 取引が通った: 使った回数・村人の経験・プレイヤーの経験値を足し、画面を送り直す。
pub fn traded(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, villager: u64, done: &[(usize, u8)], out: &mut Outbox, rng: &mut Rng) {
    let Some(m) = ents.mobs.list.get_mut(&villager) else { return };
    let Some(st) = m.trade.as_mut() else { return };
    let before = st.tier();
    let mut xp = 0;
    for &(i, times) in done {
        let Some(o) = st.offers.get_mut(i) else { continue };
        o.uses = (o.uses + times as i32).min(o.max_uses);
        st.exp += o.trader_exp * times as i32;
        if o.reward_exp {
            // BDS: 1 回 3〜6
            for _ in 0..times {
                xp += rng.range(3, 6);
            }
        }
    }
    let up = st.tier() > before;
    // done が空 = 取引の要求を断った: 回数は変えず、画面（UpdateTrade）だけ送り直す。
    // クライアントは押した時点で自分の画面の回数を進めてしまうので、送り直さないと「品は動かないのに回数だけ上限」に見える（12/14 運営の報告）
    if !done.is_empty() {
        crate::console::log(crate::console::Level::Info, &format!("[取引] 村人 {villager} 経験 {} 段 {}→{} 必要 {:?} {:?}", st.exp, before, st.tier(), st.need, done));
        m.meta_dirty = true;
        if let Some(s) = sessions.get(&id) {
            vlife::on_trade(m, s, done.iter().map(|d| d.1 as i32).sum());
        }
        // 取引のたびの ActorEvent 23（VillagerHappy）は送らない: BDS 1.26.70.3 は取引で送らなかった（実測: 農民と 2〜3 回取引して 0 回）
    }
    let pos = m.center();
    let name = m.name.clone().unwrap_or_else(|| custom_trade(m.def()).map(|t| t.name.clone()).or_else(|| m.def().professions.iter().find(|p| p.variant == m.variant).map(|p| p.name.clone())).unwrap_or_default());
    let st = m.trade.as_ref().unwrap();
    let tier = st.tier();
    if dbg() {
        eprintln!("取引: {villager} と {:?} が通った/送り直し（村人の経験 {}・段 {tier}{}）", done, st.exp, if up { "・上がった" } else { "" });
    }
    // 取引が通るたびの声。まとめて買っても 1 回。段が上がったときの村人の音は無い（BDS 1.26.70.3 12/23・par/OpVa。前は levelup を鳴らしていた）
    if !done.is_empty() {
        send_to(out, &m.viewers, &voice(m, "haggle.yes"));
    }
    // 経験と段（エンティティの 101〜103）を、画面の更新より先に届ける。後からだと取引画面のバーが古い数のまま（12/16 資源1）
    if !done.is_empty() {
        let p = m.meta_packet(0);
        send_to(out, &m.viewers, &p);
    }
    let st = m.trade.as_ref().unwrap();
    if let Some(s) = sessions.get_mut(&id) {
        let hero = s.body.effects.level(crate::game::effects::VILLAGE_HERO);
        if let Some(t) = s.trading.as_mut().filter(|t| t.villager == villager) {
            let view = st.view(m.cure, hero);
            let nbt = trade::client_offers_nbt(st, m.cure, hero, &shared.tables, &shared.blocks);
            t.offers = view;
            t.exp = st.exp;
            out.push(id, trade::update_trade(t.window, tier, villager as i64, s.runtime_id as i64, &name, &nbt));
        }
    }
    if xp > 0 {
        ents.orbs.spawn(shared, sessions, out, pos, xp, rng);
    }
}

/// /summon など: 名前を付けて出す。
pub fn summon(ents: &mut Entities, shared: &Shared, def: usize, pos: [f32; 3], yaw: f32, name: Option<String>) -> u64 {
    summon_ex(ents, shared, def, pos, yaw, name, None)
}

/// /summon の出来事つき（独自モブ: minecraft:entity_spawned の代わりにその出来事を起こす。BDS と同じ）
pub fn summon_ex(ents: &mut Entities, shared: &Shared, def: usize, pos: [f32; 3], yaw: f32, name: Option<String>, event: Option<&str>) -> u64 {
    let rid = ents.mobs.spawn_ex(shared, def, pos, yaw, true, Some(event.unwrap_or("minecraft:entity_spawned")));
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        if name.is_some() || m.def().id != npc::ID {
            // NPC は 112（NameRawText）も同じ名前（BDS 1.26.70.3: /summon npc ... Bob → 4=Bob・112=Bob）
            if let (Some(n), Some(x)) = (name.as_ref(), m.npc.as_deref_mut()) {
                x.raw_name = n.clone();
            }
            m.name = name;
        }
        // バニラの出来事: 飼い慣らす（馬・ロバなど。BDS の minecraft:on_tame）
        if m.def().custom.is_none() && event == Some("minecraft:on_tame") && (m.def().ride.is_some() || m.def().tame.is_some()) {
            m.tamed = true;
        }
    }
    rid
}

/// スポーンエッグの名前（〜_spawn_egg の前の部分）→ モブの定義。モブの名前と違う卵が 2 つある
/// （BDS 1.26.70.3: evoker → evocation_illager・tropical_fish → tropicalfish。12/10 まではこの 2 つの卵が使えなかった）
pub fn egg_def(mob: &str) -> Option<usize> {
    let m = match mob {
        "evoker" => "evocation_illager",
        "tropical_fish" => "tropicalfish",
        m => m,
    };
    tables().find(m)
}

/// /summon の音の名前: 水の中なら spawn の代わりに ambient.in.water（BDS 1.26.66: 牛・イカ・エンダーマンを水の中に出して見た。
/// 足か体の真ん中が水）
pub fn summon_sound(shared: &Shared, m: &Mob) -> &'static str {
    let h = m.def().height;
    let wet = shared.world().is_some_and(|w| {
        [m.pos[1], m.pos[1] + h * 0.5].iter().any(|&y| {
            let b = w.block_at([m.pos[0].floor() as i32, y.floor() as i32, m.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            matches!(crate::game::blocks::state::short(&shared.blocks, b), "water" | "flowing_water")
        })
    });
    if wet { "ambient.in.water" } else { "spawn" }
}

/// /kill など: 死なせる（ドロップあり）。
pub fn kill(ents: &mut Entities, rid: u64) -> bool {
    match ents.mobs.list.get_mut(&rid) {
        Some(m) if m.dead.is_none() => {
            if crate::script::active() {
                crate::script::events::mob_killed(m);
            }
            m.health = 0.0;
            m.cmd_killed = true;
            // クッションは /kill では何も落とさず、音もしない（BDS 1.26.70.3）
            if let Some(hanging::Hang::Cushion { killed }) = m.hang.as_deref_mut() {
                *killed = true;
            }
            true
        }
        _ => false,
    }
}

/// クリエイティブのプレイヤーが殴った乗り物は、1 回で壊れて何も落とさない（BDS 1.26.70.3。
/// /damage … entity <クリエイティブの人> でも同じ・ダメージが 1 でも壊れる）
pub fn creative_break(m: &mut Mob) {
    if m.def().vehicle.is_some() && m.dead.is_none() {
        m.health = 0.0;
        m.no_drop = true;
    }
}

/// ブロックに埋まったとき、外へ押し出される体か。BDS 1.26.70.3 で測った（12/23 #1610・OpEb.js・OpEc.js）: モブとボートは出る。
/// トロッコ・防具立て・エンドクリスタルは、少し掛かっただけでも丸ごとでも、その場に止まったまま。
pub(crate) fn depenetrates(m: &Mob) -> bool {
    let d = m.def();
    d.collide && m.stand.is_none() && m.hang.is_none() && d.vehicle != Some(defs::VehicleKind::Minecart) && d.id != "minecraft:ender_crystal"
}

/// ブロックと当たる体の幅・高さ（collision_box × minecraft:scale）。
/// BDS 1.26.70.3 で測った（12/20 #1545。tools なし: /srv/bulk/work/wedge-1545）: 幅 1.331・scale 1.21 の独自モブ（アドオンの墓守）を
/// ブロックに 0.305 掛かる所へ出すと、ちょうど半幅 0.805（= 1.331 × 1.21 ÷ 2）の位置まで押し出された。
/// 前は幅を 1.0 で切り（1a73640d から）、scale も掛けていなかったので、幅 1.6 の墓守が幅 1 の隙間（祭壇のロードストーンと横の石の間）に
/// 入り込み、体の半分が両側のブロックに埋まったまま殴ってきた。
/// 乗り物（ボート・トロッコ）は今までどおり（人が動かす・レールに乗る物で、幅 1 の水路・線路を通す）
pub(crate) fn body_box(m: &Mob) -> (f32, f32) {
    let d = m.def();
    if d.vehicle.is_some() {
        return (d.width.min(1.0), d.height);
    }
    m.size()
}

/// サーバーが位置を変えた（ピストンで押された）: 見ている人へ MoveActorAbsolute（BDS も差分でなくこれ）
pub fn send_pos(m: &mut Mob, out: &mut Outbox) {
    send_to(out, &m.viewers, &m.move_packet(false));
    m.sent_pos = m.pos;
}

/// /tp など: 動かす。
pub fn teleport(ents: &mut Entities, rid: u64, pos: [f32; 3], rot: Option<[f32; 2]>, out: &mut Outbox) {
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        m.pos = pos;
        m.vel = [0.0; 3];
        m.fall = 0.0;
        if let Some([y, p]) = rot {
            m.yaw = y;
            m.head_yaw = y;
            m.pitch = p;
        }
        m.ai.path.clear();
        fly::moved(m);
        // シュルカーは動かした先のマスに付き直す（BDS 1.26.70.3 12/26 bp/KaroShk2: teleport・tryTeleport・/tp のどれもその場に残る。
        // 前は覚えているマスへ次の tick に引き戻していた。#1545）
        m.ai.x.shk.at = None;
        // 別の次元へ（execute in ... tp）: 見ている人から消し、次の見える範囲の処理で出し直す
        let d = crate::game::dim::current();
        // dimension_bound: 次元を移らない（KDS のモブはゲートを通らないので、別の次元への /tp だけを止める＝その次元のまま同じ座標へ。推測）
        let bound = heart::guarded(m) || bp_parts::parts(m.def()).and_then(|p| p.dim_bound).is_some();
        if m.dim != d && bound {
            send_to(out, &m.viewers, &m.move_packet(true));
        } else if m.dim != d {
            m.dim = d;
            send_to(out, &m.viewers, &pk::remove_actor(rid as i64));
            m.viewers.clear();
            m.ai = Ai { fuse: -1, ..Default::default() };
        } else {
            send_to(out, &m.viewers, &m.move_packet(true));
        }
        m.sent_pos = pos;
        m.sent_rot = [byte_angle(m.pitch), byte_angle(m.yaw)];
        m.sent_head = byte_angle(m.head_yaw);
    }
}

// ---- 1 tick ----

/// 浮遊の 1 tick 後の上への速さ（level = 1 から。Java の LivingEntity.travel と同じ式。BDS 1.26.70.3 12/26 bp/KaroLev1）
fn levitate(v: f32, level: i32) -> f32 {
    (v + (0.05 * level as f32 - v) * 0.2) * 0.98
}

#[cfg(test)]
mod levitate_tests {
    /// 動いた高さ（BDS 1.26.70.3: 付けて 2・3・4・5・10・20・40・80 tick 目。段 1 と 3）
    #[test]
    fn heights_match_bds() {
        for (level, want) in [(1, [0.01, 0.027, 0.051, 0.079, 0.262, 0.699, 1.605, 3.42]), (3, [0.029, 0.082, 0.152, 0.237, 0.786, 2.097, 4.814, 10.259])] {
            let (mut v, mut y, mut got) = (0.0f32, 0.0f32, vec![]);
            for t in 1..=80 {
                y += v;
                v = super::levitate(v, level);
                if [2, 3, 4, 5, 10, 20, 40, 80].contains(&t) {
                    got.push(y);
                }
            }
            for (g, w) in got.iter().zip(want) {
                assert!((g - w).abs() < 0.003, "{level}: {got:?}");
            }
        }
    }
}

fn difficulty_scale(dmg: f32, difficulty: i32) -> f32 {
    match difficulty {
        0 => 0.0,
        1 => (dmg / 2.0 + 1.0).min(dmg),
        3 => dmg * 1.5,
        _ => dmg,
    }
}

/// tick の間、モブは ents.mobs から取り出して動かしている（take）。そのままスクリプトの before（entityHurt など）を呼ぶと、
/// JS からはどのモブも見えない（殴ったゾンビの isValid が false・getComponent が読めない。12/13 カスタムの盾が防げなかった）。
/// f の間だけ取り出したものを ents.mobs へ戻す（入れ替えるだけ。f の中で m を使わないこと）。
pub(crate) fn lend<R>(m: &mut Mobs, ents: &mut Entities, f: impl FnOnce() -> R) -> R {
    if !crate::script::active() {
        return f();
    }
    std::mem::swap(m, &mut ents.mobs);
    let r = f();
    std::mem::swap(m, &mut ents.mobs);
    r
}

/// tick の中で落ちるブロック・雲が消える前の知らせ（entityRemove・動的プロパティとタグを捨てる）。BDS の before では removedEntity がまだ有効なので、
/// モブを ents へ戻して呼ぶ
pub(super) fn lend_removing(m: &mut Mobs, ents: &mut Entities, rid: u64, died: bool) {
    if !crate::script::active() {
        return;
    }
    if let Some(p) = m.proj(rid) {
        lend(m, ents, || crate::script::events::light_removing(rid, p.ty, p.pos, p.dim, died));
    }
}

/// 1 tick 進める（Entities::tick から呼ぶ）。
pub fn tick(ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    let started = std::time::Instant::now();
    let cpu0 = crate::game::perf::thread_cpu_us();
    let mut m = std::mem::take(&mut ents.mobs);
    m.tick += 1;
    let now = m.tick;
    // 地形の覚えは tick をまたいで持ち、変わったブロックだけ忘れる。念のため 1 分に 1 回は全部忘れる
    if now % 1200 == 0 {
        m.terrain.clear();
        for t in m.terrain_x.iter_mut() {
            t.clear();
        }
    }
    m.terrain.sync(shared.worlds.first());
    for (i, t) in m.terrain_x.iter_mut().enumerate() {
        t.sync(shared.worlds.get(i + 1));
    }
    for (i, l) in m.light.iter_mut().enumerate() {
        l.sync(shared, shared.worlds.get(i));
    }
    if now % 200 == 0 {
        m.terrain.clear_sky();
        for t in m.terrain_x.iter_mut() {
            t.clear_sky();
        }
    }
    let tick_dist: i32 = shared.config.props.get("tick-distance").and_then(|v| v.parse().ok()).unwrap_or(4).clamp(2, 12);
    // 持ったままにする距離: BDS は見える距離（view-distance）の中のチャンクを読み込んだままにし、モブも有効のまま（動かすのは tick-distance の中だけ）。
    // 12/8 ロビー: 9 チャンク先の銀河鉄道の車両が karo では手放されて isValid=false になり、列車が組み上がらなかった
    let keep_dist: i32 = shared.config.props.get("view-distance").and_then(|v| v.parse().ok()).unwrap_or(10).clamp(tick_dist + 2, 32);
    let players: Vec<PlayerView> = sessions
        .iter()
        .filter(|(_, s)| s.state == State::InGame)
        .map(|(&id, s)| PlayerView {
            id,
            rid: s.runtime_id,
            feet: [s.position[0], s.position[1] - 1.62, s.position[2]],
            eye: s.position,
            yaw: s.yaw,
            pitch: s.pitch,
            targetable: !s.dead && matches!(s.game_mode, 0 | 2) && s.health > 0.0,
            view_blocks: (s.chunk_radius.clamp(2, 16) * 16) as f32,
            pumpkin: s.inv.armor[0].as_ref().is_some_and(|h| shared.tables.name(h.id) == "minecraft:carved_pumpkin"),
            dim: s.dim,
            held: s.inv.held().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default(),
            sleeping: s.body.sleeping,
            invisible: s.body.effects.has(crate::game::effects::INVISIBILITY),
            armor: s.inv.armor.iter().take(4).filter(|a| a.is_some()).count() as u8,
            half: 0.3,
            gold: piglin::wears_gold(&s.inv.armor, &shared.tables),
            guarded: s.container.is_some_and(|c| piglin::guarded_box(shared, s.dim, c.pos)),
            trading: s.trading.as_ref().map(|t| t.villager),
            sneaking: s.body.sneaking,
            skull: s.inv.armor[0].as_ref().map_or(0, |h| ai::skull_of(shared.tables.name(h.id))),
            tall: s.body.height(),
        })
        .collect();
    // 次元ごとのプレイヤー（モブが見る・狙うのは同じ次元の人だけ）
    if let Ok(mut r) = AIM_RIDS.lock() {
        r.clear();
        r.extend(players.iter().map(|p| (p.id, p.rid, p.targetable)));
    }
    let by_dim: [Vec<PlayerView>; crate::game::dim::SLOTS] = std::array::from_fn(|d| players.iter().filter(|p| crate::game::dim::idx(p.dim) == d).cloned().collect());
    let difficulty = shared.body.difficulty();
    bp_parts::DIFF.store(difficulty.clamp(0, 3) as u8, std::sync::atomic::Ordering::Relaxed);
    // underwater_mount_breathing: 乗っている人が水の中でも息ができる乗り物（survival.rs が見る）
    if now % 10 == 0 {
        let l: Vec<u64> = m.list.values().filter(|x| x.rider.is_some() && bp_parts::mount_breathing(x.def())).map(|x| x.rid).collect();
        *bp_parts::BREATH_MOUNTS.lock().unwrap() = l;
    }
    let time = shared.time.load(std::sync::atomic::Ordering::Relaxed);
    let raining = shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false);
    let sky = spawn::sky_level(time, raining);
    let player_chunks: Vec<(i32, i32, i32)> = players.iter().map(|p| (p.dim, (p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4)).collect();
    // /tickingarea の中（次元ごと）もプレイヤーの近くと同じに動かす
    let near = |d: i32, c: (i32, i32), r: i32| player_chunks.iter().any(|p| p.0 == d && (p.1 - c.0).abs() <= r && (p.2 - c.1).abs() <= r) || shared.ws.in_ticking_area_in(d, c);

    // 毎 tick モブごとに使う「人の近くか」は、作っておいた一覧で引く
    {
        let mut key = player_chunks.clone();
        key.sort_unstable();
        key.push((i32::MIN, tick_dist, 0));
        if key != m.near_key {
            m.near_set.clear();
            for &(d, px, pz) in &player_chunks {
                for cx in px - tick_dist..=px + tick_dist {
                    for cz in pz - tick_dist..=pz + tick_dist {
                        m.near_set.insert((d, cx, cz));
                    }
                }
            }
            m.near_key = key;
        }
    }
    // tick_world のモブ（ゲート・国のコア）のまわりを動かす（1 秒に 1 回。world_state の ent_ticking）
    static TICK_WORLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let tick_world_on = *TICK_WORLD.get_or_init(|| std::env::var("KARO_TICK_WORLD").map(|v| v != "0").unwrap_or(true));
    if tick_world_on && now % 20 == 0 && shared.world().is_some() {
        let mut present: Vec<HashMap<(i32, i32), i32>> = vec![HashMap::new(); crate::game::dim::SLOTS];
        for mb in m.list.values() {
            if mb.dead.is_some() {
                continue;
            }
            let Some(e) = mb.def().custom.and_then(custom::entity) else { continue };
            if !e.has_tick_world() {
                continue;
            }
            if let Some(r) = e.tick_world(&mb.groups) {
                let c = ((mb.pos[0].floor() as i32) >> 4, (mb.pos[2].floor() as i32) >> 4);
                let slot = present[crate::game::dim::idx(mb.dim)].entry(c).or_insert(r);
                *slot = (*slot).max(r);
            }
        }
        for d in crate::game::dim::all() {
            let p = &present[crate::game::dim::idx(d)];
            shared.ws.update_entity_ticking(d, p, |c| m.loaded.contains(&(d, c.0, c.1)));
        }
    }
    // 読み込み・手放し（1 秒に 1 回）
    let t_load = std::time::Instant::now();
    // どこで時間を使ったか（人の近く・ティック領域・手放しまでの通算 ms）
    let mut lap = [0u128; 3];
    // 読み込みは 1 回に LOAD_BUDGET まで。残りは次の tick に続ける（12/11: 8 人が新しい場所へ着いた tick に
    // 648 チャンクを一度に読んで 2.6 秒止まった。1 チャンク 4 ms ほど = 入れ物の宝の表・エンティティの記録を読む）
    const LOAD_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);
    if (now % 20 == 1 || m.load_more) && shared.world().is_some() {
        m.load_more = false;
        'first: for r in 0..=tick_dist {
            for &(d, px, pz) in &player_chunks {
                let _dim = crate::game::dim::enter(d);
                for cx in px - r..=px + r {
                    for cz in pz - r..=pz + r {
                        if (cx - px).abs().max((cz - pz).abs()) != r {
                            continue;
                        }
                        // まだ無いチャンク（地形生成の途中）は、できてから読む（先に読むと生成で入れたモブが出ない）
                        if m.loaded.contains(&(d, cx, cz)) {
                            continue;
                        }
                        // 調べるだけでも時間がかかることがある（ワールドのロック待ち・リージョンを読む）ので、先に持ち時間を見る
                        if m.unready.get(&(d, cx, cz)).is_some_and(|&t| now < t + 20) {
                            continue;
                        }
                        if t_load.elapsed() >= LOAD_BUDGET {
                            m.load_more = true;
                            break 'first;
                        }
                        if chunk_ready(shared, cx, cz) {
                            m.unready.remove(&(d, cx, cz));
                            m.loaded.insert((d, cx, cz));
                            m.load_chunk(shared, cx, cz);
                            // karo の chunkLoad（script/kevents_dmg.rs）
                            crate::script::kevents_dmg::chunk(true, d, cx, cz);
                        } else {
                            m.unready.insert((d, cx, cz), now);
                        }
                    }
                }
            }
        }
        lap[0] = t_load.elapsed().as_millis();
        if now % 200 == 1 {
            m.unready.retain(|_, t| now < *t + 100);
        }
        let mut made = now % 4 != 0;
        for d in crate::game::dim::all() {
            if d > 0 && shared.world_in(d).is_none() {
                continue;
            }
            let cs: Vec<(i32, i32)> = shared.ws.ticking_in(d).iter().copied().collect();
            let _dim = crate::game::dim::enter(d);
            for c in cs {
                if !m.loaded.contains(&(d, c.0, c.1)) && chunk_ready(shared, c.0, c.1) {
                    m.loaded.insert((d, c.0, c.1));
                    m.load_chunk(shared, c.0, c.1);
                    crate::script::kevents_dmg::chunk(true, d, c.0, c.1);
                } else if !made && !m.loaded.contains(&(d, c.0, c.1)) && !m.unready.contains_key(&(d, c.0, c.1)) && crate::worldgen::server::get_dim(d).is_some() {
                    // 地形がまだ無い所は作る（4 tick に 1 つ頼む）。前は人が見に行くまで作られず、/tickingarea を置いても
                    // スクリプトの getBlock がずっと undefined だった（12/22。BDS は tickingarea のチャンクを作って読み込む）
                    made = true;
                    if let Some(w) = shared.world_in(d) {
                        // 作るのは裏のスレッド（バニラの地形はここで作ると 1 つで最大 1 秒 tick が止まった 12/23）
                        if !w.has_chunk(crate::world::bedrock::ChunkPos { x: c.0, z: c.1, dim: d }, &shared.blocks, shared.fallback_block) {
                            crate::worldgen::server::request_ticking(d, c.0, c.1);
                        }
                        m.unready.insert((d, c.0, c.1), now);
                    }
                }
            }
        }
        lap[1] = t_load.elapsed().as_millis();
        let far: Vec<(i32, i32, i32)> = m.loaded.iter().copied().filter(|&(d, x, z)| !near(d, (x, z), keep_dist)).collect();
        for (d, x, z) in far {
            // 手放しも同じ持ち時間の中で（残りは次の tick）
            if t_load.elapsed() >= LOAD_BUDGET * 2 {
                m.load_more = true;
                break;
            }
            m.loaded.remove(&(d, x, z));
            let _dim = crate::game::dim::enter(d);
            let gone = m.store_chunk(shared, x, z, true, true, &ents.items, out);
            ents.forget_items(sessions, out, &gone);
            // karo の chunkUnload（script/kevents_dmg.rs）
            crate::script::kevents_dmg::chunk(false, d, x, z);
        }
        for (rid, v) in std::mem::take(&mut m.shots_gone) {
            send_to(out, &v, &pk::remove_actor(rid as i64));
        }
        lap[2] = t_load.elapsed().as_millis();
        // 奈落の下（コマンドで y=-1000 などへ飛ばされたもの。止まっていても消す）
        let void: Vec<u64> = m.list.values().filter(|x| x.pos[1] < env::gone_y(x.def(), x.dim) && !x.boss).map(|x| x.rid).collect();
        for rid in void {
            m.remove(shared, rid, out);
        }
        // 読み込んでいないチャンクにいる、残さないモブ（湧いたあと遠くへ）は消す
        let stray: Vec<u64> = m.list.values().filter(|x| !x.boss && !near(x.dim, x.chunk(), tick_dist + 2)).map(|x| x.rid).collect();
        for rid in stray {
            let Some(x) = m.list.get(&rid) else { continue };
            // 残すモブは見える距離の中なら持ったまま（動かさない。BDS と同じくスクリプトから isValid のまま）
            if x.persistent && near(x.dim, x.chunk(), keep_dist) {
                continue;
            }
            let c = x.chunk();
            // まだ読み込み済みのチャンク（手放しが持ち時間で次の tick へ回った）は、手放しに任せる。
            // ここで書いて手放すと、次の tick の手放しが空のまま書き直してモブが記録から消えた（12/17 #1561）
            if x.persistent && m.loaded.contains(&(x.dim, c.0, c.1)) {
                continue;
            }
            let _dim = crate::game::dim::enter(x.dim);
            if x.persistent {
                let gone = m.store_chunk(shared, c.0, c.1, true, false, &ents.items, out);
                ents.forget_items(sessions, out, &gone);
            } else {
                m.remove(shared, rid, out);
            }
        }
        // 読み込んでいないチャンクにある落とし物（読み込んである所から飛んで出た・入れ替えで引き継いだ・コマンドで遠くに出した）は、
        // モブの残すものと同じく、見える距離の外なら記録へ書いて手放す（BDS と同じく、読み込まれていない所では年齢が進まず、次に読み込んだとき戻る）
        let mut stray_items: Vec<(i32, (i32, i32))> = ents
            .items
            .values()
            .filter(|e| shared.world_in(e.dim).is_some())
            .map(|e| (e.dim, crate::game::entities::item_chunk(e)))
            .filter(|&(d, c)| !m.loaded.contains(&(d, c.0, c.1)) && !near(d, c, keep_dist))
            .collect();
        stray_items.sort_unstable();
        stray_items.dedup();
        for (d, c) in stray_items {
            let _dim = crate::game::dim::enter(d);
            let gone = m.store_chunk(shared, c.0, c.1, true, false, &ents.items, out);
            ents.forget_items(sessions, out, &gone);
        }
    }
    m.late_bds(shared, t_load, LOAD_BUDGET);
    // 記録から読んだ落とし物を出す（同じ番号がもう出ていれば出さない。入れ替えで引き継いだ物と二重にしない）
    for (d, c) in std::mem::take(&mut m.found_items) {
        let _dim = crate::game::dim::enter(d);
        ents.restore_item(shared, sessions, out, &c);
    }
    if t_load.elapsed().as_millis() >= 25 {
        let us = |i: usize| LOAD_US[i].swap(0, std::sync::atomic::Ordering::Relaxed) / 1000;
        eprintln!(
            "モブ: 読み込み・手放しが重い {} ms（読み込み済み {} チャンク・通算 人の近く {}・ティック領域 {}・手放し {}・前回からの内訳 絵画など {}・宝の表 {}・あるかの調べ {} ms）",
            t_load.elapsed().as_millis(),
            m.loaded.len(),
            lap[0],
            lap[1],
            lap[2],
            us(0),
            us(1),
            us(2)
        );
    }
    // 1 分ごとに記録へ書く（プレイヤーの保存と同じ区切り。止めたときも main から save_all）。
    // 12/8: 5 分では、落ちたときに飼い慣らし・取引・名づけが最大 5 分ぶん戻っていた
    if now % 1200 == 0 {
        m.save_all(shared, &ents.items);
    }
    // ピースフルでは敵は消える
    if difficulty == 0 {
        let hostile: Vec<u64> = m.list.values().filter(|x| x.def().category == "monster" && !x.boss).map(|x| x.rid).collect();
        for rid in hostile {
            m.remove(shared, rid, out);
        }
    }

    // エンドクリスタル（crystal.rs）。消える物があるので、動かす順（ids）を決める前に
    crystal::tick(&mut m, shared, ents, sessions, out, difficulty);
    let crystal_def = tables().by_id.get(crystal::ID).copied().unwrap_or(usize::MAX);

    let mut ph: Vec<(&str, u128)> = vec![("前", started.elapsed().as_micros())];
    // 動かす
    let mut actions: Vec<Action> = vec![];
    let mut ids: Vec<u64> = m.list.keys().copied().collect();
    // 道を探す数（path_budget）は 1 tick に 4 体まで。m.list は毎 tick 同じ順に回るので、前は後ろの順のモブに番が回らず、
    // 道を待ったまま立ち止まり続けた（#1545 資源1 の村人 52 体がほとんど動かない）。始める所を毎 tick ずらして、全部のモブに順に番を回す
    if !ids.is_empty() {
        let k = (m.tick as usize) % ids.len();
        ids.rotate_left(k);
    }
    let mut active = 0;
    let mut path_budget = 4usize;
    let mut gone = vec![];
    let mut died = vec![];
    let mut doused: Vec<([i32; 3], [f32; 3], f32)> = vec![];
    let mut rng = std::mem::replace(&mut m.rng, Rng::new());
    let mut buf = std::mem::take(&mut m.buf);
    // 押し合い（push.rs）: 動かす前に速さへ足す
    let mut push_st = std::mem::take(&mut m.push);
    push::tick(&mut m, sessions, &mut push_st);
    m.push = push_st;
    // 乗っている乗り物を先に動かす（ride.rs）・トロッコ（cart.rs）
    ride::tick(&mut m, shared, sessions, out, &mut rng);
    cart::tick(&mut m, shared, ents, sessions, out, &mut rng, difficulty);
    for rid in ids {
        let Mobs { list, terrain, terrain_x, near_set, .. } = &mut m;
        let mob = list.get_mut(&rid).unwrap();
        // モブの次元で動かす（ワールド・配る先。src/game/dim.rs）
        let _dim = crate::game::dim::enter(mob.dim);
        // シュルカーは体が動く前に付くマスを決める（出た・読んだ・動かした直後だけ。shulker.rs の place）
        if mob.ai.x.shk.at.is_none() && mob.def().id == shulker::ID {
            shulker::place(mob);
        }
        let terrain = if mob.dim == 0 { terrain } else { &mut terrain_x[crate::game::dim::idx(mob.dim).max(1) - 1] };
        let players = &by_dim[crate::game::dim::idx(mob.dim)];
        // ドラゴン戦のドラゴン・水晶は dragon.rs、ほかのエンドクリスタルは crystal.rs が動かす
        if mob.boss || mob.def == crystal_def {
            continue;
        }
        if mob.dead.is_some() {
            if !mob.loot_due.is_empty() {
                drop_due(mob, terrain, &mut buf, shared, ents, sessions, out, &mut rng);
            }
            // behavior.dragondeath のモブは 200 tick かけて上がってから消える（custom_ai/extra2.rs）
            let limit = if mob.bpx.is_some() { custom_ai::death_ticks(mob) } else { 20 };
            if limit > 20 {
                mob.pos[1] += 0.1;
            }
            let t = mob.dead.as_mut().unwrap();
            *t += 1;
            if *t >= limit {
                gone.push(rid);
            }
            continue;
        }
        // 体力が 0 になったモブ（人の一撃で倒れたなど。人の攻撃は tick の外で入る）は、もう考えない・殴らない。
        // 前は死ぬ判定（下の died）より先に think と殴るが動き、殴られて怒ったゾンビピグリン・オオカミ・ゴーレムなどが
        // 倒れる tick に反撃していた（BDS 1.26.70.3 は倒れたモブは反撃しない）。倒れ始めたウィザーは wither.rs が動かす
        if mob.health <= 0.0 && mob.def().id != wither::ID {
            if !died.contains(&rid) {
                died.push(rid);
            }
            continue;
        }
        // 自然に湧いたものが消えるか（1 秒に 1 回）。下の「遠いモブは止める」と間引きより前に見る。前は間引きの後ろの now % 20 で見ていて、
        // 24 マスより遠くで落ち着いているモブは番号が奇数だと一度も、48 マスより遠いと 4 体に 3 体が一度も見られず、消えずに残っていた。
        // 残った分が全体の上限 200 をふさぎ、装置（湧くたびに倒す所）へ回る数が BDS の半分より少なかった（12/24）
        if !mob.persistent && (now + rid) % 20 == 0 && fades(mob, players, tick_dist, now, &mut rng) {
            gone.push(rid);
            continue;
        }
        let c = mob.chunk();
        if !near_set.contains(&(mob.dim, c.0, c.1)) && !shared.ws.in_ticking_area_in(mob.dim, c) {
            continue; // 遠いモブは止める
        }
        // 絵画・結び目は動かない（支えは hanging::tick）
        if mob.hang.is_some() {
            mob.age += 1;
            continue;
        }
        if (now + rid) % 20 == 0 || mob.age < 2 {
            let p = mob.pos;
            mob.near2 = players.iter().map(|q| (q.feet[0] - p[0]).powi(2) + (q.feet[2] - p[2]).powi(2)).fold(f32::MAX, f32::min);
        }
        // 近くに人がいない、のんびりしているモブは間引く（24 より遠いと 2 tick に 1 回・48 より遠いと 4 tick に 1 回）
        let stirred = terrain.stirred(mob.pos, mob.size().0);
        let calm = !stirred
            && !mob.nudged
            && mob.ai.target.is_none()
            && mob.on_ground
            && mob.fire_ticks == 0
            && mob.effects.list.is_empty()
            && mob.ai.panic_until <= mob.age
            && mob.rider.is_none()
            && !mob.rail
            && !mob.meta_dirty
            && !armor_stand::shaking(mob)
            // 押された乗り物・防具立ては、止まるまで毎 tick 動かす（BDS 1.26.70.3 12/24 bp/KaroMc1。前は人から 24 より遠いと 1 tick おきで、
            // 止まるまでに 2 倍かかった）。殴られて飛んでいるモブも同じ
            && !((mob.def().vehicle.is_some() || mob.stand.is_some()) && mob.vel[0].abs() + mob.vel[2].abs() > 0.003)
            && (mob.ai.stun == 0 || matches!(mob.def().brain, Brain::Vehicle | Brain::Stand))
            // 導火線に火のついた物（start_exploding_forced のクリーパー）
            && !mob.ai.lit
            // 嫌いな相手から離れている
            && mob.ai.x.scared == 0
            // 突進・高跳びの途中のヤギ
            && !goat::busy(mob)
            // 薬を飲んでいるウィッチ（BDS 1.26.70.3 12/24 bp/KaroCs2: 人から離れていても、どれも 33 tick で飲み終えた。間引くと 63 tick かかる）
            && !(witch::drinking(mob) && mob.def().id == witch::ID)
            // 祝い・巡回の隊長・ラヴェジャーの咆哮（raider.rs）
            && !raider::busy(mob)
            && mob.health > 0.0
            // 奈落の床で止まっているモブは間引かない（傷の間隔が 2 倍・4 倍に延びる）
            && !crate::world::terrain_gen::in_void(mob.pos[1])
            // 仕事場・鐘・家へ歩いている村人は間引かない（間引くと 2 倍・4 倍遅く歩く。12/23 #1545）。集会のあとの仕事の時間は 10000〜11000 の 1000 tick だけで、
            // 人が 50 マスほど離れていると、鐘から約 30 マス先の仕事場に着くのが 10800 ごろになっていた（BDS 1.26.70.3 は 10200 に 16 人中 15 人が着いた）
            && !(mob.ai.goal.is_some() && mob.vl.as_ref().is_some_and(|v| v.anchor.is_some() && !v.sleeping))
            // 水の中のモブは間引かない（流れに押されて動くので、間引くと 2 倍・4 倍遅く流れる。BDS 1.26.70.3 は人から 30 離れた
            // 水路のゾンビピグリンも 1 tick に 0.07 ずつ流れた。12/18 #1566 資源1 の水流に乗らない・ボタンまで来ない。
            // tools/use-cmp/wallzp/genzp.py。前の KDS は 1 tick おきで 0.035 だった）
            && !physics::in_water(terrain, shared, mob.pos, mob.size().1);
        if calm {
            let nearest = mob.near2;
            let every = if nearest > 48.0 * 48.0 { 4 } else if nearest > 24.0 * 24.0 { 2 } else { 1 };
            if (now + rid) % every != 0 {
                continue;
            }
        }
        active += 1;
        mob.age += 1;
        if mob.def().custom.is_some() && custom::tick(mob, &mut rng) {
            gone.push(rid);
            continue;
        }
        let d = mob.def();
        life::per_tick(mob, out);
        armor_stand::tick(mob, out);
        // クライアントが動かしている乗り物・レールの上のトロッコは、体の動きを使わない
        let driven = mob.rider.is_some() && mob.driven_at > 0 && mob.age < mob.driven_at + 10;
        // モブと戦っている間は、相手のモブだけを人の形で見せる（mobfight.rs）
        let foe = mob.ai.foe.take();
        let seen: &[PlayerView] = foe.as_ref().map_or(&players[..], |f| &f[..]);
        let mut ctx = ai::Ctx { sh: shared, t: terrain, players: seen, tick: now, rng: &mut rng, sky, difficulty, path_budget: &mut path_budget, actions: &mut actions };
        let had_target = mob.ai.target.is_some();
        ai::think(mob, &mut ctx);
        if std::mem::take(&mut mob.ai.xb_send) {
            // クロスボウを込めた・撃った: 手の物を chargedItem つき／なしで送る（BDS 1.26.70.3 は込め終わりと撃つときに MobEquipment）
            let st = mob.equipment.clone().map(|mut s| {
                let mut tag = s.nbt.take().unwrap_or_default();
                tag.0.retain(|(k, _)| k != "chargedItem");
                if mob.ai.xb_loaded {
                    if let Some(a) = shared.tables.by_name("minecraft:arrow") {
                        let one = Stack { id: a.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
                        let mut c = crate::game::inventory::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
                        c.0.retain(|(k, _)| k != "Slot");
                        tag.insert("chargedItem", crate::proto::nbt::Value::Compound(c));
                    }
                }
                s.nbt = (!tag.0.is_empty()).then_some(tag);
                s
            });
            send_to(out, &mob.viewers, &crate::game::inventory::mob_equipment(mob.rid, &st, 0, 0, &shared.tables));
        }
        // 狙う相手を見つけた: BDS は LevelSoundEvent mob.warning（子は mob.warning.baby。音があるのはシロクマだけ。12/8 gt-join griefsnd）
        if !had_target && mob.ai.target.is_some() {
            actions.push(Action::Sound { mob: rid, name: if mob.is_baby() { "mob.warning.baby" } else { "mob.warning" } });
        }
        look::tick(mob, terrain, shared, &mut rng, out);
        // 体の動き
        let (fw, fh) = mob.size();
        let water = physics::in_water(terrain, shared, mob.pos, fh);
        // ドラウンドの泳ぐ姿（SWIMMING 印 57）。前は印を一度も立てず、泳ぐ速さは出ても立ったまま動いて「泳がない」ように見えた（12/20 運営）
        if d.id == "minecraft:drowned" {
            let dy = mob.ai.goal.map(|(g, _)| g[1] - mob.pos[1]).unwrap_or(0.0);
            newmob::set_flag(mob, 57, ai::drowned_swims(water, mob.ai.goal.is_some(), mob.on_ground, dy));
        }
        if water != mob.head_wet && ambient::water_variant(d) {
            mob.head_wet = water;
            mob.meta_dirty = true;
        }
        // 大釜の中（溶岩なら溶岩と同じ・水なら火が消える。survival.rs cauldron_douse）
        let cauldron = if mob.fire_ticks > 0 || !d.fire_immune {
            let cell = [mob.pos[0].floor() as i32, (mob.pos[1] + 0.01).floor() as i32, mob.pos[2].floor() as i32];
            match shared.body.kinds.get(&terrain.block(shared, cell)) {
                Some(crate::game::survival::Kind::CauldronLava) => Some((cell, true)),
                Some(crate::game::survival::Kind::CauldronWater) => Some((cell, false)),
                // 溶岩の大釜は縁に立っても燃える（BDS: 中に入れない幅の牛を上に出すと燃えて死んだ）
                _ if mob.on_ground && mob.pos[1] - mob.pos[1].floor() < 0.06 => {
                    let below = [cell[0], (mob.pos[1] - 0.05).floor() as i32, cell[2]];
                    matches!(shared.body.kinds.get(&terrain.block(shared, below)), Some(crate::game::survival::Kind::CauldronLava)).then_some((below, true))
                }
                _ => None,
            }
        } else {
            None
        };
        // 溶岩は体の箱の四隅（足元）も見る（12/12 資源4: 流れた溶岩の端で効かないかの指摘）
        let hw = fw.min(1.0) * 0.5 - 0.01;
        let lava = physics::in_lava(terrain, shared, mob.pos)
            || [(-hw, -hw), (-hw, hw), (hw, -hw), (hw, hw)].iter().any(|&(dx, dz)| physics::in_lava(terrain, shared, [mob.pos[0] + dx, mob.pos[1] + 0.01, mob.pos[2] + dz]))
            || matches!(cauldron, Some((_, true)))
            || (!d.fire_immune && d.vehicle.is_none() && physics::body_lava(terrain, shared, mob.pos, hw, fh, 0.4));
        // この tick に着いたときの、落ちた高さ（crops.rs）
        let mut fell = 0.0f32;
        // 眠っている村人は体を動かさない（ベッドの上 +0.6 に浮いたまま。vlife.rs の sleep_pose）
        let vel0 = mob.vel;
        // 流れる溶岩に運ばれる向き（ストライダーは溶岩の上に立つので除く）。触れているかは溶岩の高さではなくマスで見る:
        // 体の下の端 + 0.4 のマスが溶岩なら入っている（BDS 1.26.70.3・12/22 #1545: ブレイズは深さによらず床から 0.5〜0.6 に浮いたまま運ばれた）
        let ly = (mob.pos[1] + 0.4).floor();
        let lava_flow = if cauldron.is_none() && d.gravity && !d.families.iter().any(|f| f == "strider") && {
            let hw = fw / 2.0 - 0.001;
            [(-hw, -hw), (-hw, hw), (hw, -hw), (hw, hw)].iter().any(|&(dx, dz)| physics::in_lava(terrain, shared, [mob.pos[0] + dx, ly, mob.pos[2] + dz]))
        } {
            crate::game::fluid_push::lava_flow(shared, &mut |p| terrain.block(shared, p), [mob.pos[0], ly.min(mob.pos[1]), mob.pos[2]], fw / 2.0, fh)
        } else {
            None
        };
        let idle = driven || mob.rail || vlife::is_sleeping(mob) || (!mob.nudged && !stirred && lava_flow.is_none() && !mob.effects.has(crate::game::effects::LEVITATION) && (mob.on_ground || !d.gravity) && mob.ai.goal.is_none() && mob.vel.iter().all(|v| v.abs() < 1e-3) && !water && !fly::busy(mob) && mob.age % 20 != 0);
        if !idle {
            let yaw0 = mob.yaw;
            ai::steer(mob, &mut ai::Ctx { sh: shared, t: terrain, players: foe.as_ref().map_or(&players[..], |f| &f[..]), tick: now, rng: &mut rng, sky, difficulty, path_budget: &mut path_budget, actions: &mut actions }, water);
            // body_rotation_blocked・always_follows_head・rotation_axis_aligned（bp_parts.rs）
            if d.custom.is_some() {
                mob.yaw = bp_parts::body_yaw(mob, mob.yaw, yaw0);
            }
            let before_y = mob.pos[1];
            // 動く前に地面にいたか（摩擦はこちらで決める。Java の travel と同じで、殴られて浮いた最初の tick は地面の摩擦が効く。
            // BDS で測ると、石の上で殴られたモブは滑るブロックの上より 0.6 倍ほどしか飛ばなかった: gt-join bpcap）
            let was_ground = mob.on_ground;
            // ボート・トロッコの位置は、体の底より高い（hull.rs の base_offset）。体の箱は底から測る
            let off = hull::base_offset(d);
            if off > 0.0 {
                hull::unbury(mob, terrain, shared, off);
            }
            // 流れる水に押される（ゾンビピグリンなどが水流で流されない。12/16 運営）。落ちている物・経験値と同じ向き・強さ（fluid_push.rs。
            // BDS の水路で測った 1 tick 0.014）。水の生き物のほとんどは押されない（swim.rs の steady）。ボートは hull.rs。
            // 押すのは動く前（Java の baseTick の流れの押し → travel の move → 水の抵抗 0.8 の順）。前は動いたあとに足していて、
            // 1 tick に 0.056 しか流れなかった（BDS 1.26.70.3: 1 段の水路のゾンビピグリンは 1 tick に 0.067〜0.07。12/18 #1566）
            // 押すのは体の箱が水に触れていれば（Java の updateFluidHeightAndDoFluidPushing も箱の重なり）。前は体の真ん中の列（in_water）
            // だけ見ていて、水源の隣のボタン（水なし）のマスに真ん中が乗ったゾンビピグリンが、半分水に浸かっていても流れず止まっていた
            // （12/18 #1566 資源2 2503.7,67,-3227.5。BDS 1.26.70.3 では 8 秒で全部が泡の柱へ流れた）
            let touch = water || {
                let hw = fw.min(1.0) / 2.0 - 0.001;
                let ys = [mob.pos[1] + 0.001, mob.pos[1] + fh * 0.5];
                [(-hw, -hw), (-hw, hw), (hw, -hw), (hw, hw)].iter().any(|&(dx, dz)| {
                    ys.iter().any(|&y| matches!(shared.body.kinds.get(&terrain.fluid(shared, [(mob.pos[0] + dx).floor() as i32, y.floor() as i32, (mob.pos[2] + dz).floor() as i32])), Some(crate::game::survival::Kind::Water(_))))
                })
            };
            if touch && !(d.vehicle == Some(defs::VehicleKind::Boat) && hull::water_top(terrain, shared, mob.pos).is_some()) && !swim::steady(d) {
                // 2 層目の水（泡の柱・水を含んだブロック）も流れに入れる（Terrain::fluid。12/18 #1566）
                let mut get = |p: [i32; 3]| terrain.fluid(shared, p);
                let (depth, f) = crate::game::fluid_push::push(shared, &mut get, mob.pos, fw / 2.0, mob.pos[1], fh);
                if depth > 0.0 && f != [0.0; 3] {
                    crate::game::fluid_push::add_push(&mut mob.vel, f, crate::game::fluid_push::ITEM_PUSH);
                }
            }
            if let Some(f) = lava_flow {
                // KDS のモブは溶岩の中も空気・地面と同じ抵抗で動くので、力ではなく「流れの向きの速さが LAVA_SPEED になるまで」足す
                let along = mob.vel[0] * f[0] + mob.vel[2] * f[2];
                let k = (crate::game::fluid_push::LAVA_SPEED - along).clamp(0.0, crate::game::fluid_push::LAVA_SPEED);
                crate::game::fluid_push::add_push(&mut mob.vel, [f[0], 0.0, f[2]], k);
            }
            physics::CUR.with(|c| c.set((mob.dim, rid)));
            // クモの巣・粉雪・スイートベリーの中では遅くなる（Java の makeStuckInBlock: 巣 0.25/0.05・粉雪 0.9/1.5・ベリー 0.8/0.75。
            // 動いたあと速さは 0）。行動パックの block_movement_slowdown_immunity のブロックでは遅くならない（bp_parts.rs）
            let (bw, bh) = body_box(mob);
            // 体がブロックに埋まっていたら押し出す（BDS と同じ。physics::unstick）。トロッコ・防具立て・当たり判定なしは動かない
            let hop = std::mem::take(&mut mob.nudged);
            if depenetrates(mob) && !driven && !(off > 0.0 && hull::water_top(terrain, shared, mob.pos).is_some()) {
                // ボートは本当の幅 1.4 で見る（動くときの幅は今までどおり 1.0。水に浮いている間は、幅 1 の水路で横へずれないように見ない）
                let (uw, uh) = mob.size();
                if let Some((p, again)) = physics::unstick(terrain, shared, [mob.pos[0], mob.pos[1] - off, mob.pos[2]], uw, uh, hop) {
                    mob.pos = [p[0], p[1] + off, p[2]];
                    mob.nudged = again;
                }
            }
            // レールの外のトロッコ: 地面にいれば、動く前に横の速さを半分にする（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpA1.js: 人が押し続けると
            // 1 tick に 0.05・0.075・0.0875・0.094 と進む ＝（速さ + 0.1）× 0.5。Java の AbstractMinecart.comeOffTrack と同じ形）
            // 1 tick に動くのは 0.4 まで。宙では横の速さは減らない（同じく CpR.js・CpR2.js: 0.4 で弾くと落ちる間ずっと 0.4 ずつ・2.0 で弾いても地面で 0.2・0.1…）
            let cart = d.vehicle == Some(defs::VehicleKind::Minecart);
            // 陸のボートも、動く前に横の速さを減らす: 足もとのブロックの滑りの 2 乗（BDS 1.26.70.3 12/24 bp/KaroMc1: 石・砂 0.36・氷 0.96。
            // 前はモブと同じ 0.546 を動いたあとに掛けていて、押すと 5 倍遠くまで滑った）
            // 水の上では 0.81・深く沈んでいる間は 0.9（BDS 1.26.70.3 12/24 bp/KaroDf1・KaroAs1: 0.405・0.328・0.2657…。前は動いたあとに 0.9）。
            // 宙では減らない（0.405 のまま。前は 0.91）
            let boat = d.vehicle == Some(defs::VehicleKind::Boat);
            let afloat = if boat && off > 0.0 { hull::water_top(terrain, shared, mob.pos) } else { None };
            let land_boat = boat && was_ground && afloat.is_none();
            if let Some(top) = afloat {
                let k = if hull::draught(mob, top) > 0.93 { 0.9 } else { 0.81 };
                mob.vel[0] *= k;
                mob.vel[2] *= k;
            }
            // スライムの上では、乗り物はさらに 0.4 倍（同じ測り: ボート 0.26・トロッコ 0.2）
            let ground = (cart || land_boat) && was_ground;
            let under = if ground { terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] - off - 0.1).floor() as i32, mob.pos[2].floor() as i32]) } else { shared.air };
            let slime = if ground && shared.blocks.by_hash(under).is_some_and(|b| b.name == "minecraft:slime") { 0.4 } else { 1.0 };
            if land_boat {
                let s = crate::game::bp::block::slip(&shared.blocks, under).unwrap_or(0.6);
                mob.vel[0] *= s * s * slime;
                mob.vel[2] *= s * s * slime;
            }
            if cart {
                let k = if was_ground { 0.5 * slime } else { 1.0 };
                for i in [0, 2] {
                    mob.vel[i] = mob.vel[i].clamp(-cart::MAX, cart::MAX) * k;
                }
                // トロッコの重力は動く前（BDS 1.26.70.3 12/24 bp/KaroSt1: 出した最初の tick から 0.04・0.08・0.12 と落ちる。抵抗なし・下限 3.92）。
                // 水の中でも同じに落ちて底へ着く（bp/KaroAs1。前は水の抵抗でゆっくり沈んだ）
                mob.vel[1] = (mob.vel[1] - 0.04).max(-3.92);
            }
            // 乗り物は位置が体の底より高いので、触れているマスはその分だけ下で見る（ボートはさらに 0.375 下まで。bp/KaroSt1 のクモの巣・粉雪）
            let sink = if d.vehicle == Some(defs::VehicleKind::Boat) { 2.0 * off } else { off };
            let stuck = bp_parts::stuck(terrain, shared, [mob.pos[0], mob.pos[1] - sink, mob.pos[2]], bw, bh, d);
            let mv = match stuck {
                Some(k) => [mob.vel[0] * k[0], mob.vel[1] * k[1], mob.vel[2] * k[0]],
                None => mob.vel,
            };
            physics::STEP.with(|c| c.set(bp_parts::step_height(mob)));
            physics::DROP.with(|c| c.set(mob.fall));
            physics::WIDE.with(|c| c.set((mob.size().0 - bw).max(0.0) / 2.0));
            let r = if d.collide && cart {
                let mut r = physics::move_cart(terrain, shared, [mob.pos[0], mob.pos[1] - off, mob.pos[2]], bw, bh, mv, &mut buf);
                r.pos[1] += off;
                r
            } else if d.collide && off > 0.0 {
                let mut r = physics::move_box(terrain, shared, [mob.pos[0], mob.pos[1] - off, mob.pos[2]], bw, bh, mv, &mut buf, mob.on_ground);
                r.pos[1] += off;
                r
            } else if d.collide {
                physics::move_box(terrain, shared, mob.pos, bw, bh, mv, &mut buf, mob.on_ground)
            } else {
                // 当たり判定なし（独自モブの physics.has_collision=false）: そのまま動く
                physics::Moved { pos: [mob.pos[0] + mv[0], mob.pos[1] + mv[1], mob.pos[2] + mv[2]], on_ground: false, hit_wall: false }
            };
            physics::CUR.with(|c| c.set((i32::MIN, 0)));
            if stuck.is_some() {
                mob.vel = [0.0; 3];
                mob.fall = 0.0;
            }
            physics::STEP.with(|c| c.set(0.6));
            physics::DROP.with(|c| c.set(0.0));
            physics::WIDE.with(|c| c.set(0.0));
            // ぶつかった先がボーダーの柱か。上に果てが無いので、岸のように跳び上がらず、クモも登らない（BDS 1.26.70.3 12/25 bp/KaroBordM: 怒ったクモは
            // 柱の 0.7 手前で、床に着いたまま止まった）
            let at_border = |v: [f32; 3]| physics::border_stop(shared, [r.pos[0], r.pos[2]], bw / 2.0, [v[0], v[2]]) != [v[0], v[2]];
            // ぶつかったら跳ぶのは、道なしでまっすぐ向かっている時だけ（道を歩く時は道の段差で跳ぶ: ai::steer）
            // 追いかけていない時（歩き回り・村人の行き先）は跳ばない（12/17 運営「ゾンビピグリンと村人がずっとジャンプし続ける」）
            // 道で向かっていて、道の終わりに着いた時も跳ばない（壁ごしの相手。ai::steer が待たせる）
            if r.hit_wall && mob.on_ground && mob.ai.goal.is_some_and(|(g, _)| mob.ai.routed != Some(g)) && mob.ai.path.is_empty() && mob.ai.jump_cd == 0 && d.brain != Brain::Spider && (mob.ai.target.is_some() || mob.ai.x.prey.is_some()) {
                mob.vel[1] = 0.42;
                mob.ai.jump_cd = 10;
            } else if r.hit_wall && water && mob.ai.goal.is_some() && {
                // 水の中で岸にぶつかったら上がる（Java の LivingEntity.travel）。上がれるのは、0.6 上へずらした体が
                // ぶつからない（岸を越えられる）時だけ（Java の isFree）。前は高い壁でも毎回 0.3 跳び、ガラスで囲った水流の中で
                // ゾンビピグリンが跳ね続けて浮いていた（12/17 #1566 seam93・ika）
                let to = [r.pos[0] + mob.vel[0], r.pos[1] + mob.vel[1].max(0.0) + 0.6, r.pos[2] + mob.vel[2]];
                // 水の生き物で上がるのは、陸も歩くものが水の上へ出る時だけ（Java の魚・イルカ・カメ・カエルなども、水の中の壁では跳ねない）
                let stay = d.swim.is_some_and(|s| !s.walks || terrain.is_water(shared, to.map(|v| v.floor() as i32)));
                let mut get = |p: [i32; 3]| terrain.block(shared, p);
                !stay && !crate::game::fluid_push::box_hits(shared, &mut get, to, bw / 2.0, to[1], bh) && !at_border(mob.vel)
            } {
                mob.vel[1] = 0.3;
            } else if r.hit_wall && d.brain == Brain::Spider && mob.ai.goal.is_some() && !at_border(mob.vel) {
                mob.vel[1] = 0.2 / 0.98 + 0.08; // クモは壁を登る（このあと重力を引いて 1 tick に 0.2。BDS で測って 4 m/s）
            }
            // block_climber: はしご・ツタ・足場などの中では登り（ぶつかっている時）、落ちる速さは 0.15 まで（人と同じ値＝推測）
            if bp_parts::parts(d).and_then(|p| p.block_climber).is_some() && bp_parts::in_climbable(terrain, shared, mob.pos) {
                if r.hit_wall {
                    mob.vel[1] = 0.2 / 0.98 + 0.08;
                } else {
                    mob.vel[1] = mob.vel[1].max(-0.15 / 0.98 + 0.08);
                }
                mob.fall = 0.0;
            }
            // ファントム: 横の壁にぶつかったら急降下をやめて向きを変える（phantom.rs の glide）
            if let Some(f) = mob.ai.phantom.as_mut() {
                f.wall = r.hit_wall;
            }
            if goat::busy(mob) {
                goat::moved(mob, r.pos, r.hit_wall);
            }
            let landed = r.on_ground && !mob.on_ground;
            mob.pos = r.pos;
            mob.on_ground = r.on_ground;
            // スライム・マグマキューブ: 地面を離れた・着地したら ClientEvent（跳ぶ音と粒。slime.rs）
            if was_ground != mob.on_ground && slime::is_slime(mob) {
                slime::client_event(mob, if mob.on_ground { 1 } else { 2 }, out);
            }
            // 行動パックの can_stand_on_powder_snow: 粉雪の中へ落ちたら上に乗せる
            // キツネも（fox.json。BDS 1.26.70.3 12/23 bp/Karo1223MhX: 粉雪のマスに延べ 9297 tick いて 1 度も沈まず、凍えの傷 0。前は沈んで凍え死んだ）
            if mob.vel[1] <= 0.0 && (d.bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::ON_POWDER != 0) || d.special == newmob::Special::Fox) {
                let c = [mob.pos[0].floor() as i32, mob.pos[1].floor() as i32, mob.pos[2].floor() as i32];
                let b = terrain.block(shared, c);
                if shared.blocks.by_hash(b).is_some_and(|x| x.name == "minecraft:powder_snow") && mob.pos[1] - (c[1] as f32) < 1.0 {
                    mob.pos[1] = c[1] as f32 + 1.0;
                    mob.vel[1] = 0.0;
                    mob.on_ground = true;
                }
            }
            // 行動パックの bounciness: 落ちてきた速さ×値で跳ね返る（硫黄キューブと同じ扱い: more2.rs。BDS の式は確かめていない）
            let bounce = d.bpx.as_deref().and_then(|x| x.bounce).unwrap_or(0.0);
            // 着いた足場: 落下の傷にかける割合と、跳ね返り（スライム・ベッド）
            let floor = if landed { land_block(shared, terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] - off - 0.2).floor() as i32, mob.pos[2].floor() as i32])) } else { (1.0, 0.0) };
            if landed && bounce > 0.0 && mob.vel[1] < -0.15 {
                mob.vel[1] = -mob.vel[1] * bounce.min(1.0);
                mob.on_ground = false;
            } else if landed && floor.1 > 0.0 && mob.vel[1] < -0.15 {
                // BDS 1.26.70.3 で毎 tick の位置を測った（12/22）: 着く前の速さ × 割合で上へ。その tick の重力は、着くまでに進んだ分だけ掛からない
                // 12/24 bp/KaroSt1: 乗り物にはこの分が無く、ボートは同じ速さ・トロッコは 0.95 倍で跳ね返る。モブの分は 0.0767（ブタ・防具立て）
                let part = ((before_y - mob.pos[1]) / -mob.vel[1]).clamp(0.0, 1.0);
                mob.vel[1] = match d.vehicle {
                    Some(defs::VehicleKind::Boat) => -mob.vel[1] * floor.1,
                    Some(defs::VehicleKind::Minecart) => -mob.vel[1] * floor.1 * 0.95,
                    None => -mob.vel[1] * floor.1 + 0.0767 * part,
                };
                mob.on_ground = false;
            } else if mob.on_ground && mob.vel[1] < 0.0 {
                mob.vel[1] = 0.0;
            }
            // 落ちた高さ（着いた tick の分は入れない。BDS 1.26.70.3: 3.4〜28 マスの 10 通りで確かめた）
            if !landed && mob.pos[1] < before_y {
                mob.fall += before_y - mob.pos[1];
            }
            // 乗り物は落ちても傷つかない（TNT 付きトロッコだけは落ちると爆発する: cart.rs）
            if water || d.families.iter().any(|f| f == "chicken" || f == "blaze") || (matches!(d.brain, Brain::Vehicle | Brain::Stand) && d.id != "minecraft:tnt_minecart") {
                mob.fall = 0.0;
            }
            // 奈落の床に着いた落下の傷は無い（BDS 1.26.70.3 12/24: 牛・ゾンビ・村人・馬・クモ・独自モブを 45 マス落として、奈落の傷だけだった）
            if landed && crate::world::terrain_gen::in_void(mob.pos[1]) {
                mob.fall = 0.0;
            }
            // TNT 付きトロッコは、4 マス以上落ちて着くとすぐ爆発する（BDS 1.26.70.3 12/24 bp/KaroMc1: 3.95 は残り、4 で爆発。着いた tick の分も
            // 数える。前は 3.5 から）
            if landed && d.id == "minecraft:tnt_minecart" {
                if mob.fall + (before_y - mob.pos[1]).max(0.0) >= 3.97 {
                    mob.ai.fuse = 0;
                }
                mob.fall = 0.0;
            }
            if landed {
                fell = mob.fall;
                // 粉雪に落ちたら傷つかない（BDS 1.26.70.3 12/22: 高さ 20 から 41 種。速いと 1 tick で雪を通り抜けて下の床に着くので、足のマスで見る）
                if mob.fall > 3.0 {
                    let at = terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] + 0.01).floor() as i32, mob.pos[2].floor() as i32]);
                    if shared.blocks.by_hash(at).is_some_and(|b| b.name == "minecraft:powder_snow") {
                        mob.fall = 0.0;
                    }
                }
                // とがった鍾乳石・つららの先に落ちた: 落ちた高さ + 2.5 の 2 倍（blocks/speleothem.rs の is_spike。人は session.rs）
                if mob.fall > 0.5 {
                    let under = terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] - 0.2).floor() as i32, mob.pos[2].floor() as i32]);
                    if crate::game::blocks::speleothem::is_spike(&shared.blocks, under) {
                        let dmg = ((mob.fall + 2.5 - 3.0) * 2.0).ceil();
                        if dmg >= 1.0 && mob.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "stalagmite" }, out) > 0.0 && mob.health <= 0.0 {
                            died.push(rid);
                        }
                        mob.fall = 0.0;
                    }
                }
                // fall_damage: 落ちた傷の倍（bp_parts.rs）
                // 量は 切り上げ(落ちた高さ × 足場の割合 − 3)。馬の仲間は高さが半分（BDS 1.26.70.3 で 40 種 × 8 つの足場 × 3 つの高さを測った 12/22）
                if mob.fall > 3.0 {
                    let legs = if matches!(d.id.as_str(), "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" | "minecraft:llama" | "minecraft:trader_llama" | "minecraft:skeleton_horse" | "minecraft:zombie_horse") { 0.5 } else { 1.0 };
                    let raw = mob.fall * floor.0 * legs - 3.0;
                    let dmg = (raw * bp_parts::fall_mult(d)).ceil();
                    let hurt = dmg >= 1.0 && mob.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "fall" }, out) > 0.0;
                    if raw > 0.0 {
                        let below = terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] - 0.2).floor() as i32, mob.pos[2].floor() as i32]);
                        land_noise(mob, below, dmg > 4.0, hurt, before_y, out);
                    }
                    if hurt && mob.health <= 0.0 {
                        died.push(rid);
                    }
                }
                mob.fall = 0.0;
            }
            // 重力・抵抗
            // ボートは水面に浮く（hull.rs。体の箱の真ん中で水を見る前の式だと、位置が水面より 0.6 下で止まっていた）
            // 水の中の水の生き物（人が乗っているオウムガイは ride.rs が動かす）
            let swims = d.swim.filter(|_| water && mob.rider.is_none());
            // ハッピーガストは加速が 0.016 と小さく、小さな速さを 0 にすると東西南北から 12 度以内の向きへ飛べない（人が操縦している時も: more2::ghast_drive）。
            // ほかの飛ぶモブと水の生き物も、1 tick に .003 より小さい加速が多い（アレイ・イカ・子ガメ）
            let steered = swims.is_some() || fly::of(mob).is_some();
            let boat_top = if d.vehicle == Some(defs::VehicleKind::Boat) { hull::water_top(terrain, shared, mob.pos) } else { None };
            if let Some(top) = boat_top {
                hull::float(mob, top);
            } else if let Some(s) = swims {
                // 泳ぐ力は動く前に足した（ai::steer。ガーディアンは guardian::think）
                swim::drag(mob, s);
                if d.collide {
                    physics::bubble_push(terrain, shared, mob.pos, fw.min(1.0), fh, &mut mob.vel);
                }
            } else if water && d.id == "minecraft:xp_orb" {
                // コマンド・スクリプトで出した経験値オーブ（人が落とす物は xp.rs）。浮き方は fluid_push::orb_in_water と同じ
                let c = [mob.pos[0].floor() as i32, mob.pos[1].floor() as i32, mob.pos[2].floor() as i32];
                let depth = c[1] as f32 + if terrain.is_water(shared, [c[0], c[1] + 1, c[2]]) { 1.888 } else { 0.888 } - mob.pos[1];
                super::fluid_push::orb_in_water(&mut mob.vel, depth, [0.0; 3]);
                mob.vel = [mob.vel[0] * 0.98, mob.vel[1] * 0.98, mob.vel[2] * 0.98];
            } else if water && d.vehicle != Some(defs::VehicleKind::Minecart) {
                mob.vel[1] = mob.vel[1] * 0.8 - 0.02;
                // 浮く（behavior.float。Java の FloatGoal: 足から水面まで 0.4 より深い間だけ上へ）。
                // BDS で測ると、牛は体の下 0.6〜0.9 を沈めて浮いている（前は体ごと水の上に出ていた）
                // 上へ掻くのは 5 tick のうち 4 回（Java の FloatGoal と同じ 0.8。BDS 1.26.70.3 12/24 bp/KaroAs2: 6 の深さから浮く牛・村人・クモなど 30 種は
                // 1 tick に平均 0.06 ずつ。前は毎 tick 掻いて 0.1 ずつ）。ラクダとウサギは毎 tick。行動パックの独自モブは今までどおり毎 tick
                let lift = ai::lift(mob, |y| terrain.is_water(shared, [mob.pos[0].floor() as i32, (mob.pos[1] + y).floor() as i32, mob.pos[2].floor() as i32]));
                if let Some(up) = lift {
                    mob.vel[1] += up;
                } else if ai::floats(d) && !heart::still(mob) && terrain.is_water(shared, [mob.pos[0].floor() as i32, (mob.pos[1] + ai::float_depth(mob, fh)).floor() as i32, mob.pos[2].floor() as i32])
                    && (d.custom.is_some() || matches!(d.id.as_str(), "minecraft:camel" | "minecraft:camel_husk" | "minecraft:rabbit") || rng.next() % 5 != 0)
                {
                    mob.vel[1] += 0.04;
                }
                // water_movement の drag_factor（既定 0.8）
                let wd = d.bpx.as_deref().and_then(|x| x.water_drag).unwrap_or(0.8);
                mob.vel[0] *= wd;
                mob.vel[2] *= wd;
                // ドラウンドは水の中を相手へ 3 次元で泳ぐ（前は歩く力の 0.02 だけで、海面をじりじり進むだけだった。12/16 資源4）
                if d.families.iter().any(|f| f == "drowned") && mob.ai.goal.is_some() {
                    ai::swim_move(mob, 0.09);
                }
                // 泡の柱（ソウルサンド・マグマ）に押される。前は押す処理が無く、泡の柱は表の丸ごとの箱で壁だった（12/18 #1566）
                if d.collide {
                    physics::bubble_push(terrain, shared, mob.pos, fw.min(1.0), fh, &mut mob.vel);
                }
            } else if let Some(k) = fly::of(mob) {
                // 飛ぶ力は動く前に足した（ai::steer）
                fly::drag(mob, k, was_ground);
            } else if !d.gravity {
                // 重力なし（ガスト・ヴェックス・飛ぶ独自モブなど）: 空気の抵抗だけ
                for v in mob.vel.iter_mut() {
                    *v *= 0.91;
                }
                if mob.vel[1].abs() < 0.003 && !steered {
                    mob.vel[1] = 0.0;
                }
            } else {
                let last = mob.vel[1];
                // 浮遊・低速落下（BDS 1.26.70.3 12/26 bp/KaroLev1: 防具立て・牛・ゾンビ・馬など 20 種が同じ動き。前はモブに何も起きなかった。#1545）
                let level = mob.effects.level(crate::game::effects::LEVITATION);
                let slow = last <= 0.0 && mob.effects.has(crate::game::effects::SLOW_FALLING);
                let floaty = d.vehicle.is_none() && d.id != "minecraft:xp_orb";
                if floaty && (level > 0 || slow) {
                    mob.fall = 0.0;
                }
                mob.vel[1] = match d.vehicle {
                    None if floaty && level > 0 => levitate(last, level),
                    None if floaty && slow && d.signs.flop.is_none() => (last - 0.01) * 0.98,
                    // ボート・トロッコは重力が半分（BDS 1.26.70.3 で毎 tick の位置を測った 12/22・12/24 bp/KaroSt1: ボートは重力 0.04 のあと抵抗 0.98）。
                    // トロッコの重力は動く前に足した
                    Some(defs::VehicleKind::Boat) => (last - 0.04) * 0.98,
                    Some(defs::VehicleKind::Minecart) => last,
                    // コマンド・スクリプトで出した経験値オーブは落ちている物と同じ（BDS 1.26.70.3 12/22: 1 tick に 7.96→7.88→7.76）
                    None if d.id == "minecraft:xp_orb" => last * 0.98 - 0.04,
                    None if d.signs.flop.is_some() => d.signs.flop.unwrap().fall(last, mob.on_ground),
                    None if newmob::breeze_drag(mob) == Some(1.0) => last - 0.08,
                    _ => (last - 0.08) * 0.98,
                };
                if d.families.iter().any(|f| f == "chicken") && last < 0.0 {
                    // ニワトリはゆっくり落ちる（BDS: 落ちる速さ × 0.6 で 1 tick に 0.114。12/24 bp/KaroVh1: 落ち始めから −0.078・−0.093・−0.102。
                    // 前は速さが 0.1 を超えてから）
                    mob.vel[1] *= 0.6;
                }
                // ブレイズ: ふだんはゆっくり降りる（落ちる速さ ×0.6。Java の Blaze.aiStep。
                // BDS の blaze.json も physics（重力あり）・navigation.walk）。前は重力なしで、湧いた高さに浮いたまま降りなかった（12/14 運営）
                if d.id == "minecraft:blaze" {
                    // 溶岩の上では浮く（床の溶岩が抜けた穴にも落ちない。BDS 1.26.70.3・12/22 #1545: 床から 0.47〜0.63 の間を上下した）
                    if physics::in_lava(terrain, shared, [mob.pos[0], mob.pos[1] + 0.4, mob.pos[2]]) {
                        mob.vel[1] = last * 0.5 + 0.02;
                    }
                    if mob.vel[1] < 0.0 {
                        mob.vel[1] *= 0.6;
                    }
                    // 狙っている間の高さは blaze.rs が毎 tick 決める
                    if blaze::hovers(mob) {
                        mob.vel[1] = 0.0;
                    }
                }
                // 地面の滑り（氷・スライム・行動パックの friction。bp/block.rs の slip）
                mob.slip = if was_ground {
                    let below = terrain.block(shared, [mob.pos[0].floor() as i32, (mob.pos[1] - 0.5).floor() as i32, mob.pos[2].floor() as i32]);
                    crate::game::bp::block::slip(&shared.blocks, below).map_or(0.0, |s| s * 0.91)
                } else {
                    0.0
                };
                let mut f = if was_ground { if mob.slip > 0.0 { mob.slip } else { 0.546 } } else if d.id == "minecraft:xp_orb" { 0.98 } else { 0.91 };
                // 行動パックの friction_modifier（地面の摩擦を変える。硫黄キューブと同じ式 1−0.454×値: more2.rs。BDS とは比べていない）
                if let Some(fm) = d.bpx.as_deref().and_then(|x| x.friction_mod).filter(|v| *v != 1.0) {
                    if was_ground {
                        f = (f * (1.0 - 0.454 * fm).clamp(0.0, 0.98) / 0.546).clamp(0.0, 0.98);
                    }
                }
                // uses_uniform_air_drag: 宙では横も縦と同じ 0.98 で減る（推測）
                if !was_ground && bp_parts::parts(d).and_then(|p| p.uniform_air_drag).is_some() {
                    f = 0.98;
                }
                if cart || boat {
                    f = 1.0; // 地面の分は動く前に掛けた。宙では減らない
                }
                if let Some(k) = newmob::breeze_drag(mob) {
                    f = k;
                }
                mob.vel[0] *= f;
                mob.vel[2] *= f;
            }
            if mob.vel[0].abs() < 0.003 && !steered {
                mob.vel[0] = 0.0;
            }
            if mob.vel[2].abs() < 0.003 && !steered {
                mob.vel[2] = 0.0;
            }
        }
        // スライムの跳ぶ間隔は地面にいる間だけ数える（Java・BDS とも着いてから次まで待つ。空中でも数えると着いてすぐ跳び、倍近く速く寄ってきた。12/16 運営）
        if mob.ai.jump_cd > 0 && (mob.on_ground || !slime::is_slime(mob)) {
            mob.ai.jump_cd -= 1;
        }
        // 燃える
        let was_fire = mob.fire_ticks > 0;
        if lava && !mob.fireproof() {
            // 同じ tick に fire 1 → lava 3（合わせて 4）・火は 160 tick（BDS 1.26.70.3 で 11 種を測った 12/22。前は lava 4 が 1 回・火 300）
            mob.fire_ticks = mob.fire_ticks.max(160);
            if mob.stand.is_some() {
                armor_stand::singe(mob, 0.05, &shared.tables, out);
            } else {
                // ボート・トロッコは決まった量を毎 tick（hull::touch_damage）
                let ride = d.vehicle.map(|v| hull::touch_damage(v == defs::VehicleKind::Boat, hull::Touch::Lava));
                let a = mob.hurt(ride.unwrap_or(1.0), &Hit { player: None, fire: true, from: None, kb: 0.0, cause: "fire" }, out);
                let b = if mob.health > 0.0 && ride.is_none() { mob.hurt(4.0, &Hit { player: None, fire: true, from: None, kb: 0.0, cause: "lava" }, out) } else { 0.0 };
                if a + b > 0.0 && mob.health <= 0.0 {
                    died.push(rid);
                }
            }
        }
        // 火・魂の火・火の点いた焚き火に触れたら燃える（12/12 資源4: モブが燃えなかった。プレイヤーは survival.rs の look_around）。
        // 体の箱にかかるマスを足元と体の真ん中の高さで見る。ダメージは火 1・魂の火 2（無敵時間は hurt の側）
        if !lava && !water && !mob.fireproof() {
            let hw = fw.min(1.0) * 0.5 - 0.01;
            let (mut fire, mut camp) = (0.0f32, true);
            for y in [mob.pos[1] + 0.01, mob.pos[1] + fh * 0.5] {
                for (dx, dz) in [(-hw, -hw), (-hw, hw), (hw, -hw), (hw, hw)] {
                    let q = [(mob.pos[0] + dx).floor() as i32, y.floor() as i32, (mob.pos[2] + dz).floor() as i32];
                    let k = shared.body.kinds.get(&terrain.block(shared, q));
                    if let Some(crate::game::survival::Kind::Fire(f) | crate::game::survival::Kind::Campfire(f)) = k {
                        fire = fire.max(*f);
                        camp &= matches!(k, Some(crate::game::survival::Kind::Campfire(_)));
                    }
                }
            }
            // 頭の先だけが溶岩に触れている（溶岩の傷は無く、火の傷だけ。body_lava）
            if d.vehicle.is_none() && mob.stand.is_none() && physics::body_lava(terrain, shared, mob.pos, hw, fh, 0.001) {
                (fire, camp) = (fire.max(1.0), false);
            }
            // ボート・トロッコは焚き火では傷まない（BDS 1.26.70.3 12/24 bp/KaroSt2: 110 tick 乗せても残る。前は 60 tick で壊れた）
            if fire > 0.0 && camp && mob.stand.is_some() {
                armor_stand::prick(mob, &shared.tables, out);
            } else if fire > 0.0 && mob.stand.is_some() {
                mob.fire_ticks = mob.fire_ticks.max(160);
                armor_stand::singe(mob, 0.05, &shared.tables, out);
            } else if fire > 0.0 && !(camp && d.vehicle.is_some()) {
                // 焚き火は傷だけで、火はつかない（BDS 1.26.70.3 12/22。前は 160 tick 燃えていた）
                if !camp {
                    mob.fire_ticks = mob.fire_ticks.max(160);
                }
                let fire = d.vehicle.map_or(fire, |v| hull::touch_damage(v == defs::VehicleKind::Boat, hull::Touch::Fire(fire)));
                if mob.hurt(fire, &Hit { player: None, fire: true, from: None, kb: 0.0, cause: "fire" }, out) > 0.0 && mob.health <= 0.0 {
                    died.push(rid);
                }
            }
        }
        // サボテン: 体の箱がかかるマスか、足もと −0.2 のマス（乗っているブロック）がサボテンなら 1（無敵時間は hurt の側）。
        // 前はモブがサボテンで傷を受けなかった（12/21 かろん: サボテンの上のコンポスターに入れたアルマジロが傷を受けない）
        // ボート・トロッコは 2〜4 tick で壊れる（hull::touch_damage。前は残った）。防具立てには効かない（BDS 1.26.70.3 12/24 bp/KaroAs1・KaroAs2・KaroMc1:
        // 中でも横でも上でも体力 6 のまま。前は焚き火と同じに減って壊れた）
        if !lava && mob.stand.is_none() && cactus_touch(terrain, shared, [mob.pos[0], mob.pos[1] - hull::base_offset(d), mob.pos[2]], fw.min(1.0), fh) {
            let dmg = d.vehicle.map_or(1.0, |v| hull::touch_damage(v == defs::VehicleKind::Boat, hull::Touch::Cactus));
            mob.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "contact" }, out);
            if mob.health <= 0.0 && mob.dead.is_none() && !died.contains(&rid) {
                died.push(rid);
            }
        }
        // 畑を踏み荒らす・カメの卵を割る（crops.rs）
        if let Some(act) = crops::step(mob, terrain, shared, fell, &mut rng) {
            actions.push(Action::New { mob: rid, act });
        }
        // 溺れる・埋まる・マグマ・粉雪・ベリー・ウィザーローズ・奈落（env.rs）
        if env::tick(mob, terrain, shared, &env::Near { vel: vel0, water, raining }, out) && !died.contains(&rid) {
            died.push(rid);
        }
        if d.id == axolotl::ID {
            let rained = |m: &Mob, t: &mut physics::Terrain| {
                let p = [m.pos[0].floor() as i32, (m.pos[1] + 0.5).floor() as i32, m.pos[2].floor() as i32];
                raining && m.dim == 0 && t.sky_top(shared, p[0], p[2]) < p[1] && !spawn::no_rain_at(shared, p)
            };
            if axolotl::tick(mob, now, water, |m| rained(m, &mut *terrain), out) && !died.contains(&rid) {
                died.push(rid);
            }
        }
        if lava && d.families.iter().any(|f| f == "strider") {
            // ストライダーは溶岩に浮く（溶岩の面を歩く代わり）
            mob.vel[1] = mob.vel[1].max(0.06);
            mob.fall = 0.0;
        }
        if water {
            mob.fire_ticks = 0;
        } else if d.burns && !d.fire_immune && sky >= 12 && mob.age % 20 == 5 && (!raining || spawn::no_rain_at(shared, [mob.pos[0].floor() as i32, mob.pos[1].floor() as i32 + 1, mob.pos[2].floor() as i32])) {
            // 雨（雪も）の間は燃えないが、雨の降らない乾いたバイオーム（砂漠・メサ・サバンナ）では雨の間も燃える
            // （minecraft.wiki Rain: "No rain occurs in dry biomes such as deserts and savannas"。BDS 1.26.70.3 で撮って確かめた: spawn::no_rain_at。
            //  12/16 運営: 資源5 で昼の外でもモブが燃えない。KDS はワールドの雨だけを見て、雨の間はどこでも燃やしていなかった）
            let e = mob.eye();
            let (x, y, z) = (e[0].floor() as i32, e[1].floor() as i32, e[2].floor() as i32);
            // 頭に何かかぶっていれば燃えず、かぶり物が傷む（gear.rs）
            if y > terrain.sky_top(shared, x, z) && !gear::sun_blocked(mob, out, &shared.tables, &mut rng) {
                mob.fire_ticks = mob.fire_ticks.max(160);
            }
        }
        if let (true, Some((cell, false))) = (mob.fire_ticks > 0, cauldron) {
            mob.fire_ticks = 0;
            doused.push((cell, mob.pos, fw / 2.0));
        }
        // 馬のなかまは、ときどき 1 だけ治る（1 tick に 1/900。BDS 1.26.70.3: 撃たれたラクダが 155 回のうち 6 回、1 秒ほどのうちに 1 戻った。Java の馬と同じ）
        if mob.health > 0.0 && mob.dead.is_none() && rng.next() % 900 == 0
            && matches!(d.id.as_str(), "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" | "minecraft:camel" | "minecraft:llama" | "minecraft:trader_llama" | "minecraft:skeleton_horse" | "minecraft:zombie_horse")
        {
            let max = mob.max_hp();
            if mob.health < max {
                mob.health = (mob.health + 1.0).min(max);
                send_to(out, &mob.viewers, &pk::update_attributes(mob.rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: mob.health, default: max }], 0));
            }
        }
        if mob.fire_ticks > 0 {
            // 減らす前の残りが 20 の倍数なら 1（BDS 1.26.70.3: setOnFire(3) の牛は 2・22・42 tick めの 3 回、火属性 I は当ててから 20・40・60 tick の 3 回。人と同じ）
            let burn = mob.fire_ticks % 20 == 0;
            mob.fire_ticks -= 1;
            if burn && mob.stand.is_some() {
                armor_stand::singe(mob, 1.0, &shared.tables, out);
            } else if burn && mob.hurt(1.0, &Hit { player: None, fire: true, from: None, kb: 0.0, cause: "fire_tick" }, out) > 0.0 && mob.health <= 0.0 {
                died.push(rid);
            }
        }
        if was_fire != (mob.fire_ticks > 0) {
            mob.meta_dirty = true;
        }
        // 凍え（凍結の効果。1.26.70）: 凍え切ると 40 tick ごとに 1.5。凍結に弱いもの（ブレイズ・マグマキューブ・ストライダー）は 5 倍
        if mob.effects.freeze > 0 || mob.effects.has(crate::game::effects::FREEZING) {
            let mut ap = crate::game::effects::Applied::default();
            mob.effects.tick_freeze(mob.fire_ticks > 0, mob.age as u64, &mut ap);
            let weak = matches!(d.id.as_str(), "minecraft:blaze" | "minecraft:magma_cube" | "minecraft:strider") || d.bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::FREEZE_WEAK != 0);
            for (dmg, _, _) in ap.hurt {
                mob.immune_until = 0;
                if mob.hurt(if weak { dmg * 5.0 } else { dmg }, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "freezing" }, out) > 0.0 && mob.health <= 0.0 && !died.contains(&rid) {
                    died.push(rid);
                }
            }
        }
        // ポーションの効果
        if !mob.effects.list.is_empty() {
            let mut ap = crate::game::effects::Applied::default();
            let ended = mob.effects.tick(mob.health, &mut ap);
            for e in &ended {
                send_to(out, &mob.viewers, &crate::game::effects::mob_effect_remove(rid, e.id, 0));
            }
            if !ended.is_empty() {
                mob.meta_dirty = true;
            }
            if ended.iter().any(|e| e.id == crate::game::effects::HEALTH_BOOST) {
                mob.max_hp_changed(out);
            }
            if ap.heal > 0.0 && mob.health > 0.0 {
                let h = crate::script::events::healing(|| crate::script::events::mdesc(mob), ap.heal, "Regeneration");
                let old = mob.health;
                mob.health = (mob.health + h).min(mob.max_hp());
                crate::script::events::healed(|| crate::script::events::mdesc(mob), old, mob.health, "Regeneration");
                // 増えた体力を知らせる（BDS 1.26.70.3: 再生で 1 増えるたびに UpdateAttributes。12/13 牛で測った）
                if mob.health != old {
                    let max = mob.max_hp();
                    send_to(out, &mob.viewers, &pk::update_attributes(rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: mob.health, default: max }], 0));
                }
            }
            for (dmg, key, keep_one) in ap.hurt {
                let dmg = if keep_one { dmg.min(mob.health - 1.0) } else { dmg };
                if dmg > 0.0 {
                    // 傷を受けた直後の守り（10 tick）は効果の傷にも効く（BDS 1.26.70.3 12/22: 毒 III は 12 tick ごと・毒 V とウィザー IV は 10 tick ごと。
                    // 前は守りを消してから入れていて、毒 V が毎 tick 入っていた）
                    let cause = if key == "death.attack.wither" { "wither" } else { "magic" };
                    if mob.hurt(dmg, &Hit { player: None, fire: false, from: None, kb: 0.0, cause }, out) > 0.0 && mob.health <= 0.0 && !died.contains(&rid) {
                        died.push(rid);
                    }
                }
            }
        }
        // 奈落: 体のあるモブは 10 tick ごとに 4 受けて、床（physics.rs の collect）の上で倒れる（env.rs）。ここは、体の無い物と、床を抜けたときの保険。
        // 傷を断る独自モブが床に残ったままのときも、ここで消す（env.rs の VOID_LEFT）
        if mob.pos[1] < env::gone_y(d, mob.dim) || env::left_in_void(mob) {
            gone.push(rid);
            continue;
        }
        if mob.health <= 0.0 && !died.contains(&rid) {
            died.push(rid);
        }
        mob.sync_aim(out);
        // 送る（動いたときだけ・2 tick に 1 回）
        let flags = mob.flags();
        if flags != mob.sent_flags {
            mob.sent_flags = flags;
            mob.meta_dirty = true;
        }
        if mob.meta_dirty {
            mob.meta_dirty = false;
            send_to(out, &mob.viewers, &mob.meta_packet(now));
        }
        // 動き: 変わった所だけ MoveActorDelta で毎 tick（BDS と同じ）。32 ブロックより遠いモブは 2 tick に 1 回（帯域）
        // conditional_bandwidth_optimization: いちばん近い人が max_optimized_distance より遠い間は max_dropped_ticks まで送らない（既定 0 = いつも送る）
        let skip = bp_parts::parts(mob.def()).and_then(|p| p.bandwidth).is_some_and(|(dist, drop)| dist > 0.0 && drop > 0 && mob.near2 > dist * dist && now < mob.sent_at + drop as u64);
        if !skip && (mob.near2 <= 32.0 * 32.0 || (now + rid) % 2 == 0) {
            if let Some(p) = mob.delta_packet(now) {
                // クライアントが動かしている乗り物は、その人へは送り返さない
                let driver = mob.rider.filter(|_| mob.driven_at > 0 && mob.age < mob.driven_at + 10).map(|r| r.0);
                for &v in &mob.viewers {
                    if Some(v) != driver {
                        out.push(v, &p);
                    }
                }
            }
        }
    }
    m.buf = buf;
    ph.push(("動かす", started.elapsed().as_micros()));
    // 死ぬ（スライムの仲間は分かれる: slime.rs）
    let mut splits: Vec<slime::Split> = vec![];
    for (cell, at, hw) in doused {
        for pkt in crate::game::survival::cauldron_douse(shared, cell, at, hw) {
            out.broadcast(sessions, &pkt, None);
        }
    }
    for rid in died {
        if let Some(mob) = m.list.get_mut(&rid) {
            let _dim = crate::game::dim::enter(mob.dim);
            // ウィザーは倒れる間（200 tick）待たせる（wither.rs）
            if mob.dead.is_none() && !wither::hold(mob, out) {
                on_death(mob, shared, ents, sessions, out, &mut rng);
                vlife::on_death(&mut m.village, mob);
                effect_fx::on_mob_death(&mut m.bursts, mob);
                m.newworld.sculk.on_death(mob.dim, mob.center(), death_xp(mob));
                raid::captain_died(&mut m.raids, mob, shared, ents, sessions, out, &mut rng);
            }
        }
    }
    // /kill などで体力 0 にされた止まっているモブ
    let zero: Vec<u64> = m.list.values().filter(|x| x.dead.is_none() && x.health <= 0.0 && !x.boss && x.def != crystal_def).map(|x| x.rid).collect();
    for rid in zero {
        let mob = m.list.get_mut(&rid).unwrap();
        let _dim = crate::game::dim::enter(mob.dim);
        if wither::hold(mob, out) {
            continue;
        }
        on_death(mob, shared, ents, sessions, out, &mut rng);
        vlife::on_death(&mut m.village, mob);
        effect_fx::on_mob_death(&mut m.bursts, mob);
        m.newworld.sculk.on_death(mob.dim, mob.center(), death_xp(mob));
        raid::captain_died(&mut m.raids, mob, shared, ents, sessions, out, &mut rng);
    }
    for rid in gone {
        // スライムは倒れた体が消える時に分かれる（BDS 1.26.66: 死んで約 1 秒後に子の AddActor と親の RemoveActor が一緒）
        if let Some(mob) = m.list.get(&rid).filter(|x| x.dead.is_some()) {
            splits.extend(slime::split(mob, &mut rng));
            if mob.xp_due > 0 {
                let _dim = crate::game::dim::enter(mob.dim);
                ents.orbs.spawn(shared, sessions, out, mob.center(), mob.xp_due, &mut rng);
            }
        }
        m.remove(shared, rid, out);
    }
    for slime::Split { n, def, size, at: p, yaw, dim } in splits {
        let _dim = crate::game::dim::enter(dim);
        // 硫黄キューブの子は小（spawn_small）で出る
        let sulfur = !slime::is_slime_id(&tables().defs[def].id);
        for _ in 0..n {
            let rid = m.spawn_ex(shared, def, p, yaw, false, sulfur.then_some("minecraft:spawn_small"));
            let Some(x) = m.list.get_mut(&rid) else { continue };
            // 子ごとに born。スライムとマグマキューブの位置は、大の目の高さ（出た所 +2.08×0.85。BDS では大・中のどちらから分かれても同じ）、
            // 硫黄キューブは小の目の高さ（+0.49×0.85）
            let up = if sulfur {
                0.49 * 0.85
            } else {
                x.variant = size;
                slime::apply(x, true);
                2.08 * 0.85
            };
            x.first_sounds.push(("born", [p[0], p[1] + up, p[2]]));
        }
        if dbg() {
            eprintln!("モブ: {} が分かれた（大きさ {size} が {n} 体）", tables().defs[def].id);
        }
    }
    ph.push(("死", started.elapsed().as_micros()));
    // ほかを触る動き
    for a in actions {
        let mob = match &a {
            Action::Melee { mob, .. } | Action::Shoot { mob, .. } | Action::Explode { mob } | Action::Lay { mob, .. } | Action::EatGrass { mob, .. } | Action::EnderBlock { mob, .. } | Action::Sound { mob, .. } | Action::Noise { mob, .. } | Action::Teleported { mob, .. } | Action::New { mob, .. } => *mob,
        };
        let _dim = crate::game::dim::enter(m.list.get(&mob).map(|x| x.dim).unwrap_or(0));
        do_action(&mut m, a, shared, ents, sessions, out, &mut rng, difficulty);
    }
    ph.push(("行動", started.elapsed().as_micros()));
    // 繁殖・子供・リード（life.rs）、乗っている人を乗り物に合わせる（ride.rs）
    life::tick(&mut m, shared, ents, sessions, out, &mut rng);
    gear::pickup_tick(&mut m, shared, ents, sessions, out, &mut rng);
    hanging::tick(&mut m, shared, ents, sessions, out, &mut rng);
    villager::tick(&mut m, shared, ents, sessions, out, &mut rng);
    bell::tick(&mut m, shared, out);
    vlife::tick(&mut m, shared, ents, sessions, out, &mut rng);
    // 襲撃・パトロール（raid.rs。襲撃が無く、不吉な予感の人もいなければ数を見るだけ）
    raid::tick(&mut m, shared, ents, sessions, out, &mut rng, difficulty, &by_dim[0], tick_dist);
    evoker::tick(&mut m, ents, shared, sessions, out, &mut rng, difficulty);
    // アイアンゴーレム（golem.rs）・ファントム（phantom.rs）・ラヴェジャーに乗る襲撃者（ride.rs）
    golem::tick(&mut m, shared, sessions, out, &mut rng, &players, difficulty);
    shulker::tick(&mut m, shared, out, &mut rng);
    zhunt::tick(&mut m, shared, out, &mut rng, difficulty);
    mobfight::tick(&mut m, shared, out, &mut rng, &players);
    for a in llama::tick(&mut m, &mut rng) {
        do_action(&mut m, a, shared, ents, sessions, out, &mut rng, difficulty);
    }
    // 行動パックの独自モブの、世界とのやり取り（custom_ai.rs）
    custom_ai::world_tick(&mut m, shared, ents, sessions, out, &mut rng, &players);
    // 行動パックのモブが shareables で拾う（bp_gear.rs。バニラのモブは上の gear::pickup_tick）
    bp_gear::tick(&mut m, shared, ents, sessions, out);
    phantom::tick(&mut m, shared, sessions, &mut rng, difficulty);
    // 子供のゾンビの仲間のジョッキー（jockey.rs。乗る相手を探す・乗り物を狙う相手へ向かわせる）
    jockey::tick(&mut m, &players);
    horse_trap::tick(&mut m, shared, sessions, out, &players);
    // ボート・トロッコが、ふれたモブを乗せる（ride.rs）
    ride::resolve_links(&mut m);
    ride::pull_in(&mut m);
    ride::mob_riders(&mut m, sessions, out);
    vdoor::tick(&mut m, shared, sessions, out);
    door_break::tick(&mut m, shared, sessions, out, &mut rng);
    ravager::tick(&mut m, shared, ents, sessions, out, &mut rng);
    goat::tick(&mut m, shared, ents, sessions, out, &mut rng, &players, difficulty);
    ride::follow(&m, sessions, out);
    ph.push(("生活・乗る", started.elapsed().as_micros()));
    // 新しいモブ・スカルク・トライアルチャンバー（newmob.rs）
    newmob::tick(&mut m, shared, ents, sessions, out, &mut rng, &players, tick_dist, difficulty, sky);
    newmob::flush_items(ents, shared, sessions, out);
    ph.push(("新しいモブ", started.elapsed().as_micros()));
    arrows::tick_arrows(&mut m, ents, shared, sessions, out, difficulty, &mut rng);
    thrown::tick(&mut m, ents, shared, sessions, out, &mut rng);
    eye::tick(&mut m, ents, shared, sessions, out, &mut rng);
    fishing::tick(&mut m, shared, sessions, out, &mut rng);
    firework::tick(&mut m, shared, sessions, out);
    tnt::tick(&mut m, ents, shared, sessions, out, &mut rng, difficulty);
    falling::tick(&mut m, ents, shared, sessions, out);
    cloud::tick(&mut m, ents, sessions, out);
    lightning::tick(&mut m, shared, out);
    piglin::tick(&mut m, shared, ents, sessions, out);
    barter::tick(&mut m, shared, ents, sessions, out, &mut rng);
    hull::tick(&mut m, out);
    effect_fx::tick(&mut m, shared, sessions, out, &mut rng);
    ph.push(("矢など", started.elapsed().as_micros()));
    // エンダードラゴン戦（エンドに人がいるときだけ）
    dragon::tick(&mut m, shared, ents, sessions, out, &mut rng, &by_dim[2], difficulty);
    ph.push(("ドラゴン", started.elapsed().as_micros()));
    // 自然に湧く（1 人あたり 10 tick に 1 回。地上と、ネザー・エンド: nether_spawn.rs）。
    // 人を接続の番号で 10 組に分け、毎 tick 1 組ずつ試す。1 人が試す間隔と試し方は前（10 tick に 1 回、全員まとめて）と同じ。
    // まとめて試すと、200 人で明るさの計算（1 回 2〜3ms）が重なり、その tick だけ 20〜40ms 跳ねていた。
    // 「24 マス以内に人がいれば湧かない」は、組に関係なく同じ次元の全員で見る。
    crate::worldgen::server::GEN_RAIDERS.store(shared.body.gamerules.bool("domobspawning"), std::sync::atomic::Ordering::Relaxed);
    if shared.body.gamerules.bool("domobspawning") {
        let group = |d: usize| -> Vec<PlayerView> { by_dim[d].iter().filter(|p| spawn_slot(p.id) == now % 10).cloned().collect() };
        let g = group(0);
        if !g.is_empty() {
            natural_spawn(&mut m, shared, &g, &by_dim[0], &mut rng, difficulty, sky, tick_dist);
            ph.push(("自然湧き", started.elapsed().as_micros()));
            // 海底神殿のガーディアン（nether_spawn.rs の monument_spawn）
            nether_spawn::monument_spawn(&mut m, shared, &g, &by_dim[0], &mut rng, difficulty, tick_dist);
            ph.push(("海底神殿", started.elapsed().as_micros()));
            // 前哨基地の略奪者（outpost_spawn.rs。表 outpost-spots.txt のある鯖だけ）
            outpost_spawn::spawn(&mut m, shared, &g, &by_dim[0], &mut rng, difficulty, tick_dist);
            // 沼の小屋のウィッチ（hut_spawn.rs）
            hut_spawn::spawn(&mut m, shared, &g, &by_dim[0], &mut rng, difficulty, sky, tick_dist);
        }
        let g = group(1);
        if !g.is_empty() {
            let _dim = crate::game::dim::enter(crate::game::dim::NETHER);
            nether_spawn::spawn(&mut m, shared, &g, &by_dim[1], &mut rng, difficulty, tick_dist);
        }
        // エンドのエンダーマン（nether_spawn.rs の end_spawn）
        let g = group(2);
        if !g.is_empty() {
            let _dim = crate::game::dim::enter(2);
            nether_spawn::end_spawn(&mut m, shared, &g, &by_dim[2], &mut rng, difficulty, tick_dist);
        }
    }
    ph.push(("湧く", started.elapsed().as_micros()));
    // 見せる・隠す（新しいモブはすぐ、ほかは 10 tick に 1 回）
    // 今 tick に見せた（人, 結び目）。結び目につないだモブは、結び目より先に見せると紐が出ない（クライアントはつなぐ先を
    // 知らないまま。モブと結び目は見せる tick が番号でずれるので、ほとんど毎回モブが先になる）。結び目を見せたあとで送り直す
    let mut knots_shown: Vec<(ConnId, u64)> = vec![];
    for mob in m.list.values_mut() {
        if mob.age > 1 && (now + mob.rid) % 10 != 0 && mob.dead.is_none() {
            continue;
        }
        for p in &players {
            let dx = p.feet[0] - mob.pos[0];
            let dz = p.feet[2] - mob.pos[2];
            // 見せるのは、動かす範囲（tick-distance のチャンク）の中だけ。それより遠く、見える距離の中で持ったままのモブは見せない
            // （BDS 1.26.66 のロビー: 4 チャンク目の受付は送り、6 チャンク目のレール・9 チャンク目の銀河鉄道の車両は送らなかった。12/8）
            let (mc, pc) = (mob.chunk(), ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4));
            let in_sim = (mc.0 - pc.0).abs() <= tick_dist && (mc.1 - pc.1).abs() <= tick_dist;
            let see = p.dim == mob.dim && in_sim && dx * dx + dz * dz <= p.view_blocks * p.view_blocks && mob.dead.map_or(true, |t| t < 20);
            if see && !mob.viewers.contains(&p.id) {
                mob.viewers.insert(p.id);
                out.push(p.id, mob.add_packet());
                if matches!(mob.hang.as_deref(), Some(hanging::Hang::Knot { .. })) {
                    knots_shown.push((p.id, mob.rid));
                }
                // BDS は名札のあるモブに AddActor のあと SetActorData で名札をもう 1 回送る（ロビー。12/8）
                if mob.name.as_deref().is_some_and(|n| !n.is_empty()) {
                    out.push(p.id, mob.meta_packet(now));
                }
                custom::resend_overrides(mob, p.id, out);
                if let Some(v) = mob.move_speed {
                    out.push(p.id, mob.speed_packet(v));
                }
                for (name, at) in &mob.first_sounds {
                    out.push(p.id, said(mob, name, *at));
                }
                if mob.stand.is_some() {
                    armor_stand::show_to(mob, &shared.tables, out, p.id);
                } else if mob.equipment.is_some() {
                    out.push(p.id, crate::game::inventory::mob_equipment(mob.rid, &mob.equipment, 0, 0, &shared.tables));
                } else if let Some(b) = mob.carried {
                    out.push(p.id, crate::game::inventory::mob_equipment(mob.rid, &carried_stack(shared, b), 0, 0, &shared.tables));
                }
                if let Some(g) = mob.gear.as_ref().filter(|g| g.off.is_some()) {
                    out.push(p.id, crate::game::inventory::mob_equipment(mob.rid, &g.off, 1, 0, &shared.tables));
                }
                // 防具（gear.rs。隊長の旗・体の物も一緒に送る）
                if let Some(pk) = gear::armor_packet(mob, &shared.tables) {
                    out.push(p.id, pk);
                } else if ride::body_item(mob).is_some() {
                    // 馬の鎧・ラマのじゅうたん
                    out.push(p.id, ride::body_packet(mob, &shared.tables));
                }
                // 襲撃・パトロールの隊長の頭に不吉な旗
                if mob.captain && !mob.has_armor() {
                    if let Some(b) = raid::ominous_banner(&shared.tables) {
                        out.push(p.id, crate::game::inventory::mob_armor(mob.rid, &[Some(b)], &shared.tables));
                    }
                }
            } else if !see && mob.viewers.remove(&p.id) {
                out.push(p.id, pk::remove_actor(mob.rid as i64));
            }
        }
        mob.viewers.retain(|v| sessions.get(v).is_some_and(|s| s.state == State::InGame));
        mob.first_sounds.clear();
    }
    if !knots_shown.is_empty() {
        for mob in m.list.values() {
            let Some(k) = mob.knot else { continue };
            for &(c, _) in knots_shown.iter().filter(|x| x.1 == k) {
                if mob.viewers.contains(&c) {
                    out.push(c, mob.meta_packet(now));
                }
            }
        }
    }
    // 矢・トライデント（あとから来た人・入り直した人・読み戻したもの）
    arrows::show_arrows(&mut m, &players, sessions, now, out);
    ph.push(("見せる", started.elapsed().as_micros()));
    // KARO_MOB_HEAVY_MS: 重い tick と見なす ms（既定 30。試験で内訳を見るとき下げる）
    static HEAVY_MS: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    if started.elapsed().as_millis() >= *HEAVY_MS.get_or_init(|| std::env::var("KARO_MOB_HEAVY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(30)) {
        let mut prev = 0;
        let parts: Vec<String> = ph.iter().map(|(n, t)| { let d = t - prev; prev = *t; format!("{n} {:.1}", d as f32 / 1000.0) }).collect();
        let cpu = (crate::game::perf::thread_cpu_us() - cpu0) as f32 / 1000.0;
        eprintln!("モブ: 重い tick {now}・CPU {cpu:.1} ms（{}）", parts.join("・"));
    }
    m.rng = rng;
    m.last_active = active;
    m.last_us = started.elapsed().as_micros();
    m.sum_us += m.last_us;
    m.max_us = m.max_us.max(m.last_us);
    if now % 200 == 0 {
        if (dbg() || std::env::var_os("KARO_MOB_STATS").is_some()) && (!m.list.is_empty() || m.spawn_why[0] > 0) {
            eprintln!(
                "モブ: {} 体（動かした {}・矢 {}）1 tick 平均 {}µs 最大 {}µs・ブロックを読んだ数 {}/200tick・湧く試み {:?}・明るさ 計算 {} 回 {}µs/覚えから {} 回（覚え {}）",
                m.list.len(),
                m.last_active,
                m.arrows.len(),
                m.sum_us / 200,
                m.max_us,
                m.terrain.reads,
                m.spawn_why,
                m.light.iter().map(|l| l.computed).sum::<u64>(),
                m.light.iter().map(|l| l.us).sum::<u64>(),
                m.light.iter().map(|l| l.hits).sum::<u64>(),
                m.light.iter().map(|l| l.cached()).sum::<usize>()
            );
        }
        for l in m.light.iter_mut() {
            (l.computed, l.us, l.hits) = (0, 0, 0);
        }
        m.sum_us = 0;
        m.max_us = 0;
        m.terrain.reads = 0;
        m.spawn_why = [0; 6];
    }
    // tick の間 ents.mobs は空の仮置き。そこへ入った投げた物・落ちるブロックを本物へ移す（前は捨てていた。
    // スノーゴーレムの雪玉は ents へ入るので、絵だけ出てサーバーでは飛ばず、敵に当たらなかった。12/17 運営「敵対モブに雪玉を打たない」）
    let tmp = std::mem::take(&mut ents.mobs);
    m.thrown.extend(tmp.thrown);
    m.falling.extend(tmp.falling);
    m.falling_landed.extend(tmp.falling_landed);
    ents.mobs = m;
}

thread_local! {
    /// 今の爆発は帯電したクリーパーの物で、まだ頭を落とさせていない
    static HEADS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn do_action(m: &mut Mobs, a: Action, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    match a {
        // ボーダーの柱越しには殴れない（physics::border_between）
        Action::Melee { mob, target, .. }
            if m.list.get(&mob).is_some_and(|a| {
                let to = match mobfight::mob_of(target) {
                    Some(r) => m.list.get(&r).map(|t| t.pos),
                    None => sessions.get(&target).map(|s| s.position),
                };
                to.is_some_and(|to| physics::border_between(shared, a.pos, to))
            }) => {}
        Action::Melee { mob, target, dmg } if mobfight::mob_of(target).is_some() => {
            // 相手がモブ（mobfight.rs）。傷は難しさで変えない・手の武器の分は足す（BDS 1.26.70.3: 斧のヴィンディケーターは村人にも 13）
            let Some(mb) = m.list.get(&mob) else { return };
            let d = mb.def();
            let dmg = more::zoglin_damage(mb, rng.f32()).unwrap_or(dmg) + mb.equipment.as_ref().and_then(|e| shared.tables.info(e.id)).map(|i| i.attack.max(0) as f32).unwrap_or(0.0);
            send_to(out, &mb.viewers, &pk::actor_event(mob, 4, 0));
            send_to(out, &mb.viewers, &said(mb, "attack", [mb.pos[0], mb.pos[1] + d.height * d.scale / 2.0, mb.pos[2]]));
            mobfight::strike(m, mob, mobfight::mob_of(target).unwrap(), dmg, "entity_attack", difficulty, out, rng);
        }
        Action::Melee { mob, target, dmg } => {
            let Some(mb) = m.list.get(&mob) else { return };
            let d = mb.def();
            let (pos, viewers) = (mb.pos, mb.viewers.clone());
            let Some(s) = sessions.get_mut(&target) else { return };
            let dmg = more::zoglin_damage(mb, Rng::new().f32()).unwrap_or(dmg);
            // 手に持った武器の分を足す（BDS 1.26.66: 鉄の斧のヴィンディケーターは普通で 8 + 5 = 13。12/8 gt-join cmb）
            let dmg = dmg + mb.equipment.as_ref().and_then(|e| shared.tables.info(e.id)).map(|i| i.attack.max(0) as f32).unwrap_or(0.0);
            let dmg = difficulty_scale(dmg, difficulty);
            let axe = mb.equipment.as_ref().is_some_and(|e| shared.tables.name(e.id).ends_with("_axe"));
            if crate::game::survival::try_block(s, shared, pos, dmg, axe) {
                send_to(out, &viewers, &pk::animate(1, mob, 0.0));
                ravager::blocked(m, mob, rng);
                return;
            }
            let src = crate::game::survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some(format!("%entity.{}.name", d.id.trim_start_matches("minecraft:"))) };
            if crate::script::active() {
                // スクリプトの entityHurt の damagingEntity・entityHitEntity
                crate::script::events::mob_melee(mb, s);
            }
            let (fire_ticks, baby) = (mb.fire_ticks, mb.is_baby());
            // attack 0（Earth のゴブリンなど。傷はスクリプトが付ける）も、BDS は体力を変えずに hurt と吹き飛ばしを出す
            // beforeEvents.entityHurt の間は、取り出したモブを ents へ戻す（殴ったモブが JS から見える。lend）
            let (dealt, landed) = lend(m, ents, || {
                if dmg > 0.0 {
                    let x = crate::game::survival::hurt(s, shared, dmg, src);
                    (x, x > 0.0)
                } else {
                    (0.0, crate::game::survival::hurt_zero(s, &src))
                }
            });
            // 腕を振る: BDS 1.26.70.3 は ActorEvent 4（ゾンビ・ウィザースケルトン・ゾグリン・ゴーレムで同じ。12/13 測った）。12/13 までは Animate 1 だった
            send_to(out, &viewers, &pk::actor_event(mob, 4, 0));
            // BDS は殴るたびに LevelSoundEvent attack（音はモブの種類で決まる。12/8 gt-join griefconv）。
            // 高さは体の真ん中（BDS 1.26.70.3: ゾンビ +0.95・ゾグリン +0.7・ウィザースケルトン +1.206 = 2.01×1.2÷2。12/13 測った。前は目の高さ）
            send_to(out, &viewers, &sound_packet("attack", [pos[0], pos[1] + d.height * d.scale / 2.0, pos[2]], -1, &d.id, baby, mob as i64));
            if dealt > 0.0 {
                // 飼い主を殴ったモブを飼っているオオカミが狙う・洞窟グモの毒（tame.rs）
                tame::owner_hurt(target, mob);
                tame::on_melee_hit(s, d, difficulty);
            }
            if landed && !s.dead {
                let (vx, vz) = (s.position[0] - pos[0], s.position[2] - pos[2]);
                let l = (vx * vx + vz * vz).sqrt().max(1e-3);
                // 0.4/0.4（BDS のゾンビ・ハスク・ヴィンディケーターで測った・griefduel-p とも同じ。combat.rs でネザライトの耐性も）・ホグリン/ゾグリンは放り上げる（more2::toss）
                let kb = crate::game::combat::knockback([vx / l, vz / l], 0, false, crate::game::combat::kb_resist(s, shared));
                let v = more2::toss(d, baby, kb, 0.0);
                // apply_knockback_rules（このモブが殴った相手の飛び方。bp_parts.rs）
                let v = bp_parts::knock_rule(d, [vx / l, vz / l], crate::game::combat::kb_resist(s, shared), s.body.swimming).unwrap_or(v);
                let p = pk::set_actor_motion(s.runtime_id, v, 0);
                out.broadcast(sessions, &p, None);
                if fire_ticks > 0 && d.undead {
                    let s = sessions.get_mut(&target).unwrap();
                    // 燃えているアンデッドに殴られると燃える。BDS（普通）は最後の一撃から 1.25 秒ほどで消え、火の傷は 1 回（12/8 BDS で撮った。ほかの難しさは未確認）
                    crate::game::survival::set_on_fire(s, 25);
                }
            }
            // 棘の鎧で殴ったモブへ返す
            if dealt > 0.0 {
                let (th, spikes) = crate::game::survival::thorns(sessions.get_mut(&target).unwrap(), shared);
                if th > 0.0 {
                    if let Some(mb) = m.list.get_mut(&mob) {
                        mb.hurt(th, &Hit { player: Some((target, 0)), fire: false, from: None, kb: 0.0, cause: "thorns" }, out);
                        for _ in 0..spikes {
                            send_to(out, &mb.viewers, &crate::game::survival::thorns_sound(mb.center()));
                        }
                    }
                }
            }
            if dbg() {
                eprintln!("モブ: {} {mob} がプレイヤーを殴る {dmg:.1} → {dealt:.1}", d.id);
            }
        }
        Action::Shoot { mob, to } => {
            let Some(mb) = m.list.get(&mob) else { return };
            let d = mb.def();
            // ウィッチはポーションを投げる（witch.rs）
            match d.ranged.as_ref().map(|r| r.0.as_str()) {
                Some("minecraft:splash_potion") => {
                    witch::throw(m, shared, sessions, mob, to, out, rng);
                    return;
                }
                // ドラウンド（投げる型）は手のトライデントを投げる（下の矢と同じ道。持っているのは出たときの 1 本で、投げても減らない）
                _ if d.id == "minecraft:drowned" => {}
                // フロストバイト（投げる型）は氷の玉
                _ if d.id == "minecraft:frostbite" => {
                    thrown::mob_throw(m, shared, sessions, mob, to, thrown::Kind::IceBall, out, rng);
                    return;
                }
                _ => {}
            }
            // 火の玉（ガストは大・ブレイズは小）
            let fireball = match d.ranged.as_ref().map(|r| r.0.as_str()) {
                Some("minecraft:fireball") => 1,
                Some("minecraft:small_fireball") => 2,
                Some("minecraft:shulker_bullet") => 4,
                _ if ai::is_llama(&d.id) => 5,
                _ => 0,
            };
            let rid = shared.next_entity_id();
            let homing = if fireball == 4 { mb.ai.target } else { None };
            // ドラウンドのトライデント: 投げたあとは持ち主に戻らず（忠誠なし）、誰も拾えず、1 分（1200 tick）で消える
            // （wiki Drowned: thrown tridents cannot be picked up。Java の ThrownTrident も pickup DISALLOWED で 1200 tick）
            let trident = (d.id == "minecraft:drowned")
                .then(|| mb.equipment.clone().filter(|e| shared.tables.name(e.id) == "minecraft:trident"))
                .flatten()
                .map(|mut item| {
                    item.count = 1;
                    let e = |k: i32| crate::game::enchant::level(&item, k);
                    arrows::Trident { loyalty: 0, channeling: e(32) > 0, impaling: e(29), slot: 0, item: item.clone() }
                });
            let mob_thrown = trident.is_some();
            // 出る所・狙い・ばらつきは、どの弾も同じ決まり（aim.rs）
            let ball = match fireball {
                1 => aim::Ball::Fireball,
                2 => aim::Ball::SmallFireball,
                4 => aim::Ball::Bullet,
                5 => aim::Ball::Spit,
                _ if mob_thrown => aim::Ball::Trident,
                _ => aim::Ball::Arrow,
            };
            let (start, v) = aim::aim(mb.pos, to, &aim::of(ball, mb.size().1, difficulty), rng);
            // シュルカーの弾: 止まった所から、軸に沿って追う（arrows::shulker_steer）
            let v = if fireball == 4 { [0.0; 3] } else { v };
            let ex = arrows::ArrowEx { fireball, homing, trident, mob_thrown, tip: if fireball == 0 && !mob_thrown { arrows::mob_tip(&d.id) } else { 0 }, ..Default::default() };
            let a = Arrow { rid, pos: start, vel: v, owner: mob, owner_name: d.id.trim_start_matches("minecraft:").to_string(), age: 0, stuck: false, viewers: mb.viewers.clone(), shooter: None, ex, dim: mb.dim };
            let p = arrow_add(&a);
            send_to(out, &a.viewers, &p);
            // 音は体の真ん中から。弓のほかは shoot（BDS 1.26.70.3 12/24 bp/KaroAim1: 略奪者とピグリンのクロスボウ・ブレイズ・シュルカー・ラマも）。
            // 前は目の高さで、クロスボウは bow・シュルカーは shulker.shoot・ラマは spit だった
            let sound = match fireball {
                0 if mob_thrown => "item.trident.throw",
                0 if !ai::crossbow_mob(d) => "bow",
                _ => "shoot",
            };
            // シュルカーは開いた体の真ん中
            let from = if fireball == 4 { [mb.pos[0], mb.pos[1] + 0.99, mb.pos[2]] } else { mb.center() };
            send_to(out, &mb.viewers, &said(mb, sound, from));
            crate::script::events::other_spawned(rid, arrows::arrow_type(&a), a.pos, a.dim);
            m.arrows.insert(rid, a);
        }
        Action::Explode { mob } => {
            let Some(mb) = m.list.get(&mob) else { return };
            let d = mb.def();
            let (power, _, grief) = d.explode.unwrap_or((3.0, 1.5, true));
            // 帯電したクリーパーは 6（creeper.json の charged_exploding）。倒したモブの頭を 1 つ落とす
            let charged = mb.charged;
            let power = if charged { power * 2.0 } else { power };
            HEADS.with(|h| h.set(charged));
            let c = mb.pos;
            m.boom_from = Some((blast_from(mb), true));
            m.remove(shared, mob, out);
            explode(m, shared, ents, sessions, out, rng, c, power, grief && shared.body.gamerules.bool("mobgriefing"), difficulty, Some(mob));
            HEADS.with(|h| h.set(false));
        }
        Action::Lay { mob, item } => {
            let Some(mb) = m.list.get(&mob) else { return };
            // ニワトリの卵は姿で決まる（farm.rs）。音は entities/*.json の spawn_sound（アルマジロの甲羅は plop ではない）
            let Some(info) = shared.tables.by_name(farm::egg(mb).unwrap_or(item.as_str())) else { return };
            let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
            let pos = mb.pos;
            let snd = if mb.def().special == newmob::Special::Armadillo { "mob.armadillo.scute_drop" } else { "plop" };
            send_to(out, &mb.viewers, &said(mb, snd, pos));
            ents.spawn_item(shared, sessions, out, st, [pos[0], pos[1] + 0.3, pos[2]], [0.0, 0.1, 0.0], 10);
        }
        Action::EatGrass { mob, at } => {
            let Some(w) = shared.world() else { return };
            if !shared.body.gamerules.bool("mobgriefing") {
                return;
            }
            let Some(dirt) = shared.blocks.default_of("minecraft:dirt").map(|b| b.network_hash) else { return };
            // karo.blockChange（Mob。止められたら食べない）
            let Some(mb) = m.list.get(&mob) else { return };
            match crate::script::kevents_blocks::guard(shared, mb.dim, at, dirt, crate::script::kevents_blocks::MOB, &|| crate::script::kevents_blocks::mob_src(mb), || w.set_block(at, dirt, &shared.blocks, shared.air, shared.fallback_block)) {
                None => return,
                Some(true) => out.broadcast(sessions, &pk::update_block(at, dirt), None),
                Some(false) => {}
            }
            if let Some(mb) = m.list.get_mut(&mob) {
                mb.sheared = false;
                mb.meta_dirty = true;
                send_to(out, &mb.viewers, &pk::actor_event(mob, 10, 0));
            }
        }
        Action::EnderBlock { mob, at, take } => {
            let Some(w) = shared.world() else { return };
            if !shared.body.gamerules.bool("mobgriefing") {
                return;
            }
            let Some(mb) = m.list.get_mut(&mob) else { return };
            if mb.dead.is_some() {
                return;
            }
            let cur = w.block_at(at, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            // karo.blockChange（Mob。持ち上げる・置く）の source は先に作る（mb を握ったまま呼ぶので）
            let ksrc = if crate::script::kevents_blocks::on(crate::script::kevents_blocks::MOB) { crate::script::kevents_blocks::mob_src(mb) } else { serde_json::Value::Null };
            let kdim = mb.dim;
            if take {
                if mb.carried.is_some() || !ai::ender_holdable(shared, cur) {
                    return;
                }
                if crate::script::kevents_blocks::guard(shared, kdim, at, shared.air, crate::script::kevents_blocks::MOB, &|| ksrc.clone(), || w.set_block(at, shared.air, &shared.blocks, shared.air, shared.fallback_block)) == Some(true) {
                    out.broadcast(sessions, &pk::update_block(at, shared.air), None);
                    mb.carried = Some(cur);
                    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mob, &carried_stack(shared, cur), 0, 0, &shared.tables));
                    // 上の草花などは支えが無くなって落ちる（BDS: 草ブロックを持つと上のポピーが物になる）
                    crate::game::blocks::support_check(sessions, shared, [at[0], at[1] + 1, at[2]], at, out, ents, rng);
                }
            } else {
                let Some(rid) = mb.carried else { return };
                if cur != shared.air {
                    return;
                }
                if crate::script::kevents_blocks::guard(shared, kdim, at, rid, crate::script::kevents_blocks::MOB, &|| ksrc.clone(), || w.set_block(at, rid, &shared.blocks, shared.air, shared.fallback_block)) == Some(true) {
                    out.broadcast(sessions, &pk::update_block(at, rid), None);
                    mb.carried = None;
                    send_to(out, &mb.viewers, &crate::game::inventory::mob_equipment(mob, &None, 0, 0, &shared.tables));
                }
            }
        }
        Action::Teleported { mob, from } => {
            if let Some(mb) = m.list.get(&mob) {
                // 道筋の粒（BDS 1.26.66: 1018 の前に LevelEventGeneric 2023。End は着いたブロックの真ん中・Variation は体の幅と高さ）
                let d = mb.def();
                send_to(out, &mb.viewers, &pk::teleport_trail(from, [mb.pos[0], mb.pos[1] + 0.5, mb.pos[2]], d.width, d.height));
                send_to(out, &mb.viewers, &pk::level_event(1018, from, 0));
                send_to(out, &mb.viewers, &pk::level_event(1018, mb.pos, 0));
            }
        }
        Action::Sound { mob, name } => {
            if let Some(mb) = m.list.get(&mob) {
                let p = voice(mb, name);
                if name == "ambient" {
                    // いつもの鳴き声は統合版のクライアントが自分で鳴らす（BDS 12/8: 牛・ゾンビ・村人・スケルトンを 2 分ずつ見て 0 回）。
                    // Java のクライアントは鳴らさないので Java の人にだけ送る（java/fx.rs が SOUND にする）
                    for &v in mb.viewers.iter().filter(|v| crate::java::is_java(**v)) {
                        out.push(v, &p);
                    }
                } else {
                    send_to(out, &mb.viewers, &p);
                }
            }
        }
        Action::Noise { mob, name, at, named } => {
            if let Some(mb) = m.list.get(&mob) {
                send_to(out, &mb.viewers, &if named { said(mb, name, at) } else { mob_sound(name, at, "") });
            }
        }
        Action::New { mob, act } => newmob::act(m, mob, act, shared, ents, sessions, out, rng, difficulty),
    }
}

/// 空気のブロックのネットワークの番号（ハッシュ。BDS と同じ固定の値）
const AIR_HASH: i32 = -604749536;

/// エンダーマンが持っているブロックの物（手の物で見せる・死んだら落とす）
pub fn carried_stack(shared: &Shared, b: u32) -> Option<Stack> {
    let n = crate::game::blocks::state::name(&shared.blocks, b).to_string();
    let info = shared.tables.by_name(&n)?;
    Some(Stack { id: info.id, meta: 0, count: 1, block_rid: shared.tables.item_block(&n, 0), nbt: None, stack_id: 0 })
}

/// 生き物でない物（乗り物・エンドクリスタル・掛かっている物・経験値の玉）。投げたポーション・残留の雲・落ちてきたブロックが効かない
/// （BDS 1.26.70.3 12/24 bp/KaroDf1: 負傷のスプラッシュと 7 マス上からの金床で、ボート・トロッコ・クリスタルとも残った。前は壊れた）
pub(super) fn lifeless(m: &Mob) -> bool {
    let d = m.def();
    d.vehicle.is_some() || m.hang.is_some() || matches!(d.id.as_str(), "minecraft:ender_crystal" | "minecraft:xp_orb")
}

/// モブが起こす爆発の、傷の距離を測る点（Mobs::boom_from。クリーパーで足元 + 1.62 = 高さ × 0.9）
pub(super) fn blast_from(m: &Mob) -> [f32; 3] {
    [m.pos[0], m.pos[1] + m.size().1 * 0.9, m.pos[2]]
}

/// 爆発（Java と同じ光線の式: 16×16×16 の方向へ強さ×(0.7〜1.3) を 0.3 ずつ、(爆発耐性+0.3)×0.3 を引きながら進む）。
/// 体へは 2×強さ の範囲で 衝撃 = (1-距離/(2×強さ))×見えている割合（thrown::seen）。傷は (衝撃²+衝撃)/2×7×2×強さ+1、押す速さは 向き×衝撃。
/// 押すのはプレイヤー・モブ・落ちている物・経験値・火のついた TNT・落ちているブロック・花火（矢・投げた物は消える）。さえぎりはブロックを消す前の形で見る（Java と同じ順）。
/// 壊れる TNT ブロックはドロップせず、10〜39 tick で爆発する火のついた TNT になる。
#[allow(clippy::too_many_arguments)]
pub fn explode(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, c: [f32; 3], power: f32, break_blocks: bool, difficulty: i32, source: Option<u64>) {
    let dim = crate::game::dim::current();
    let from = m.boom_from.take();
    // 1. 壊すブロックを決める（まだ消さない）
    let mut broken: Vec<[i32; 3]> = vec![];
    let mut olds: Vec<u32> = vec![];
    // 世界の上下の外（y が -64 より下・319 より上に離れた所）での爆発は、壊すブロックの箱が裏返る
    // （大きさが負 → capacity overflow で本体が落ちた。12/7 実機の TNT）ので、ブロックは見ない
    let reach = power.ceil() as i32 * 2 + 2;
    let (wlo, whi) = crate::world::terrain_gen::y_cur();
    let in_world = c[1].floor() as i32 + reach >= wlo && c[1].floor() as i32 - reach < whi;
    if break_blocks && in_world {
        if let Some(w) = shared.world() {
            let r = reach;
            let min = [c[0].floor() as i32 - r, (c[1].floor() as i32 - r).max(wlo), c[2].floor() as i32 - r];
            let max = [c[0].floor() as i32 + r, (c[1].floor() as i32 + r).min(whi - 1), c[2].floor() as i32 + r];
            let area = w.read_box(min, max, &shared.blocks, shared.air, shared.fallback_block);
            let (sy, sz) = ((max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize);
            // 箱の中の番号（外なら None）
            let index = |p: [i32; 3]| -> Option<usize> {
                if (0..3).any(|i| p[i] < min[i] || p[i] > max[i]) {
                    return None;
                }
                Some((((p[0] - min[0]) as usize) * sz + (p[2] - min[2]) as usize) * sy + (p[1] - min[1]) as usize)
            };
            let at = |p: [i32; 3]| -> Option<u32> { index(p).map(|i| area[i]) };
            // もう壊すと決めた所（箱の中の番号ごと。前は HashSet<[i32; 3]>）
            let mut seen = vec![false; area.len()];
            // ブロックごとの (止める・爆発耐性・水か溶岩か)。同じブロックが続くので直前の 1 つを覚える
            let air = shared.air;
            let max_res = m.boom_max_res;
            let mut last: (u32, (bool, f32, bool)) = (air, (false, 0.0, false));
            let mut props_of = |h: u32| -> (bool, f32, bool) {
                if h == last.0 {
                    return last.1;
                }
                let props = shared.tables.blocks.get(&h);
                // ウィザーの頭蓋骨: 壊さないブロック（wither::immune）は止める・青は耐性を max_res までに
                let immune = max_res.is_some() && shared.blocks.by_hash(h).is_some_and(|b| wither::immune(&b.name));
                let v = (
                    props.is_some_and(|x| x.hardness < 0.0) || immune,
                    props.map(|x| x.blast).unwrap_or(0.0).min(max_res.unwrap_or(f32::MAX)),
                    shared.body.kinds.get(&h).is_some_and(|k| matches!(k, crate::game::survival::Kind::Water(_) | crate::game::survival::Kind::Lava)),
                );
                last = (h, v);
                v
            };
            for i in 0..16 {
                for j in 0..16 {
                    for k in 0..16 {
                        if !(i == 0 || i == 15 || j == 0 || j == 15 || k == 0 || k == 15) {
                            continue;
                        }
                        let mut d = [i as f32 / 15.0 * 2.0 - 1.0, j as f32 / 15.0 * 2.0 - 1.0, k as f32 / 15.0 * 2.0 - 1.0];
                        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                        d = d.map(|x| x / l * 0.3);
                        let mut s = power * (0.7 + rng.f32() * 0.6);
                        let mut p = c;
                        while s > 0.0 {
                            let b = [floor_i(p[0]), floor_i(p[1]), floor_i(p[2])];
                            let Some(ix) = index(b) else { break };
                            let h = area[ix];
                            if h != air {
                                let (stop, blast, liquid) = props_of(h);
                                if stop {
                                    break; // 岩盤などは止める
                                }
                                s -= (blast + 0.3) * 0.3;
                                if s > 0.0 && !liquid && !seen[ix] {
                                    seen[ix] = true;
                                    broken.push(b);
                                }
                            }
                            p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                            s -= 0.225;
                        }
                    }
                }
            }
            // 入れ物の処理の途中（ありえないはず）だけは、中身を無くさないようにブロックエンティティのあるものを残す
            if shared.bw().try_lock().is_err() {
                broken.retain(|&b| w.block_entity(b, &shared.blocks, shared.fallback_block).is_none());
            }
            olds = broken.iter().map(|&b| at(b).unwrap_or(shared.air)).collect();
        }
    }
    // スクリプトの explosion（before: cancel で起こさない・壊すブロックを変える。after は壊したあと）
    let boom_src = m.boom_src.take();
    let script_src = if crate::script::events::explosion_wanted() {
        source.and_then(|r| m.list.get(&r)).map(crate::script::events::mdesc).or(boom_src).unwrap_or(serde_json::Value::Null)
    } else {
        serde_json::Value::Null
    };
    if crate::script::events::explosion_wanted() {
        // 取り出したモブは戻しておく（起こしたモブが JS から見える。lend）
        match lend(m, ents, || crate::script::events::explosion_before(shared, dim, script_src.clone(), &broken)) {
            None => return,
            Some(keep) if keep != broken => {
                let old: HashMap<[i32; 3], u32> = broken.iter().copied().zip(olds.iter().copied()).collect();
                broken = keep.into_iter().filter(|b| old.contains_key(b)).collect();
                olds = broken.iter().map(|b| old[b]).collect();
            }
            _ => {}
        }
    }
    // karo.blockChange（Explosion。正式の before のあとに 1 回。止めた位置は壊さない）
    let mut kb_after = vec![];
    if !broken.is_empty() && crate::script::kevents_blocks::on(crate::script::kevents_blocks::EXPLOSION) {
        let src = source.and_then(|r| m.list.get(&r)).map(crate::script::events::mdesc).unwrap_or(serde_json::Value::Null);
        let entries: Vec<([i32; 3], u32, u32)> = broken.iter().zip(olds.iter()).map(|(&b, &o)| (b, o, shared.air)).collect();
        let r = crate::script::kevents_blocks::batch(&shared.blocks, dim, &entries, crate::script::kevents_blocks::EXPLOSION, &|| src.clone());
        if !r.stop.is_empty() {
            (broken, olds) = broken.iter().zip(olds.iter()).filter(|(b, _)| !r.stop.contains(*b)).map(|(&b, &o)| (b, o)).unzip();
        }
        kb_after = r.afters;
    }
    // 煙と音は同じ次元の人へ（BDS 1.26.66 と同じ。12/7 gt-join tntcap で撮った）:
    // LevelEvent 2025（ParticlesExplosion。data = 強さ）→ LevelEventGeneric 2026（ParticlesBlockExplosion。
    // 中心・強さ・壊したブロックの一部の位置の NBT）→ LevelSoundEvent explode（actor なし）。
    // 同じ tick・同じチャンクの爆発は BOOM_FX_PER_CHUNK 個までにする（大量の TNT でクライアントの描画が重くなる。
    // 同じ所に重なる煙と音なので見た目はほぼ変わらない）。乱数は送らないときも同じだけ引く（あとの結果を変えない）
    let fx_ok = {
        let (t, seen) = &mut m.boom_fx;
        if *t != m.tick {
            *t = m.tick;
            seen.clear();
        }
        let n = seen.entry((dim, floor_i(c[0]) >> 4, floor_i(c[2]) >> 4)).or_insert(0);
        *n = n.saturating_add(1);
        *n <= BOOM_FX_PER_CHUNK
    };
    if fx_ok {
        let fx = pk::level_event(2025, c, power.round() as i32);
        let blk = explosion_particles(c, power, &broken, rng);
        let snd = mob_sound("explode", c, "");
        // 爆発のあるチャンクを持っている人だけへ（12/21。前は同じ次元の全員へ送っていて、TNT・クリーパーの装置の分を全員が受け取っていた）
        let (cx, cz) = (floor_i(c[0]) >> 4, floor_i(c[2]) >> 4);
        for (&id, s) in sessions.iter() {
            if s.state == State::InGame && s.wants_chunk_in(dim, cx, cz) {
                out.push(id, fx.clone());
                out.push(id, blk.clone());
                out.push(id, snd.clone());
            }
        }
    } else {
        for _ in &broken {
            rng.f32();
        }
    }
    // 2. 体へ（傷と押す）
    let reach = power * 2.0;
    let mut burnt: Vec<u64> = vec![];
    let mut burnt_orbs: Vec<u64> = vec![];
    let from_wither = source.and_then(|r| m.list.get(&r)).is_some_and(|x| x.def().id == wither::ID);
    let name = if from_wither { "wither" } else { source.map(|_| "creeper").unwrap_or("tnt") };
    let skip = m.boom_skip;
    // 傷の原因: モブ・TNT は entityExplosion、エンドクリスタル・スクリプト（元なし）・ベッドは blockExplosion（BDS 1.26.70.3。ベッドは測っていない）
    let by_entity = source.is_some() || m.boom_tnt;
    let by_mob = source.is_some() && from.is_none();
    let (from, knock) = from.unwrap_or((c, by_entity));
    {
        let Mobs { list, tnt, arrows, thrown, falling, rockets, terrain, terrain_x, .. } = &mut *m;
        let terrain = if dim == 0 { terrain } else { &mut terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
        // 衝撃（距離と見えている割合）と、押す向き（中心から目へ）
        // モブは体の幅の半分だけ近く数え、押す向きは 足元＋高さ×0.9 へ（half。BDS 1.26.70.3 で牛・ホグリン・ゴーレム・人を強さ 1/3/4・
        // 距離 0.8〜4 で測った 12/22。ウィンドチャージ wind_burst と同じ形。人は足元からの距離のまま）
        // 見えている割合は、体（幅 w・高さ h）の中に並べた点のうち、中心まで見通せる点の割合（thrown::seen。ウィンドチャージと同じ数え方）。
        // BDS 1.26.70.3 12/24 bp/KaroEx1: 石・ハーフ・柵・板ガラス・葉・塀の 16 通りの陰で、ゴーレム・ウシ・ニワトリ・ゾンビ・人の傷 96 件が
        // 全部この割合で合う。前は体の角と真ん中の 9 点を 0.3 刻みで見ていて、柵や板ガラスの後ろでは陰が無いのと同じ傷を受けた。
        // 同じ場所に重なった TNT・落とし物は数え直さない
        let mut last = ([f32::NAN; 3], (0.0f32, 0.0f32), 0.0f32);
        let mut impact = |terrain: &mut Terrain, feet: [f32; 3], half: f32, size: (f32, f32), eye: [f32; 3]| -> Option<(f32, [f32; 3])> {
            let dist = ((0..3).map(|i| (feet[i] - from[i]).powi(2)).sum::<f32>().sqrt() - half).max(0.0) / reach;
            if dist > 1.0 {
                return None;
            }
            if last.0 != feet || last.1 != size {
                last = (feet, size, thrown::seen(terrain, shared, c, feet, size.0, size.1));
            }
            let seen = last.2;
            let imp = (1.0 - dist) * seen;
            let d = [eye[0] - c[0], eye[1] - c[1], eye[2] - c[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let dir = if l > 1e-4 { d.map(|x| x / l) } else { [0.0; 3] };
            Some((imp, dir))
        };
        // 端数は切らない（BDS 1.26.70.3 12/22: 強さ 1 を牛の 1.5 横で 5.882・人の 1.5 横で 3.17）
        let dmg_of = |imp: f32| (imp * imp + imp) / 2.0 * 7.0 * reach + 1.0;
        for (_, s) in sessions.iter_mut().filter(|(_, s)| s.state == State::InGame && !s.dead && s.dim == dim && s.game_mode != 6) {
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            let Some((imp, dir)) = impact(terrain, feet, 0.0, (0.6, 1.8), s.position) else { continue };
            let dmg = dmg_of(imp);
            let dmg = if source.is_some() { difficulty_scale(dmg, difficulty.max(1)) } else { dmg };
            if crate::game::survival::try_block(s, shared, c, dmg, false) {
                continue;
            }
            let src = crate::game::survival::Source { key: "death.attack.explosion.player", armour: true, resistance: true, fire: false, attacker: Some(format!("%entity.{name}.name")) };
            let dealt = crate::script::events::with_cause(if by_entity { "entityExplosion" } else { "blockExplosion" }, || crate::game::survival::hurt(s, shared, dmg, src));
            // TNT・モブの爆発は、殴られたときの飛び（横 0.4・上 0.4）も足される（BDS 1.26.70.3 12/24 bp/KaroTn3: TNT の横 2 で 0.986・0.857、陰で
            // 衝撃 0 でも 0.4・0.4。スクリプト・エンドクリスタルの爆発では足されない。前は足しておらず、低く近くにしか飛ばなかった）
            let kb = if knock && dealt > 0.0 && !s.dead {
                let (x, z) = (s.position[0] - c[0], s.position[2] - c[2]);
                let l = (x * x + z * z).sqrt().max(1e-3);
                crate::game::combat::knockback([x / l, z / l], 0, false, crate::game::combat::kb_resist(s, shared))
            } else {
                [0.0; 3]
            };
            if imp > 0.0 || kb != [0.0; 3] {
                s.queue(pk::set_actor_motion(s.runtime_id, [0, 1, 2].map(|i| kb[i] + dir[i] * imp), 0));
            }
        }
        for mb in list.values_mut() {
            if mb.dead.is_some() || mb.dim != dim || skip == Some(mb.rid) {
                continue;
            }
            let d = mb.def();
            let Some((imp, dir)) = impact(terrain, mb.pos, mb.size().0 / 2.0, mb.size(), [mb.pos[0], mb.pos[1] + mb.size().1 * 0.9, mb.pos[2]]) else { continue };
            if from_wither {
                if d.id == wither::ID {
                    continue;
                }
                mb.ai.x.withered = mb.age.max(1);
            }
            let fresh = mb.age >= mb.immune_until;
            let dealt = if d.id == "minecraft:tnt_minecart" {
                // 壊れずに、導火線に火がつく（cart.rs）。押されるのは同じ
                cart::lit_by_blast(mb, dmg_of(imp), by_mob, rng, out);
                0.0
            } else {
                mb.hurt(dmg_of(imp), &Hit { player: None, fire: false, from: None, kb: 0.0, cause: if by_entity { "entity_explosion" } else { "block_explosion" } }, out)
            };
            // 殴られたときの飛びも足される（上の人と同じ。無敵時間の間の続きの爆発では、衝撃の分だけ）
            let kb = knock && fresh && dealt > 0.0 && mb.health > 0.0;
            if kb {
                mb.knock([mb.pos[0] - c[0], mb.pos[2] - c[2]], 0.4);
            }
            // 帯電したクリーパー: ゾンビ・スケルトン・ウィザースケルトン・クリーパー・ピグリンの頭（1 回に 1 つ。minecraft.wiki Head）
            if mb.health <= 0.0 && head_of(&d.id).is_some() && HEADS.with(|h| h.replace(false)) {
                mb.head_drop = true;
            }
            // 防具立ては爆発で消える（飛ばない）。掛かる物も飛ばない
            if (imp > 0.0 || kb) && mb.dead.is_none() && mb.hang.is_none() && mb.stand.is_none() && d.id != crystal::ID {
                let k = (1.0 - more2::kb_resist(mb).unwrap_or(d.kb_resist)).max(0.0);
                // 地面にいたかは変えない（飛び出した tick は地面の摩擦が効く。BDS: 横 0.385→0.21→0.191）
                mb.vel = [0, 1, 2].map(|i| mb.vel[i] + dir[i] * imp * k);
                mb.ai.stun = mb.ai.stun.max(10);
                send_to(out, &mb.viewers, &pk::set_actor_motion(mb.rid, mb.vel, 0));
            }
        }
        for t in tnt.values_mut() {
            if t.dim != dim {
                continue;
            }
            let ctr = t.center();
            // 体の幅の半分だけ近く数えるのは、モブと同じ（BDS 1.26.70.3 12/24 bp/KaroEx2: 強さ 2・横 2 で 0.607、強さ 4・横 5 で 0.433）
            if let Some((imp, dir)) = impact(terrain, t.pos, 0.49, (0.98, 0.98), ctr) {
                if imp > 0.0 {
                    tnt::push(t, dir.map(|x| x * imp));
                }
            }
        }
        // 落ちている物は傷を受けて、体力（5）が尽きたら消える（BDS と同じ。ネザースターは消えない）
        for e in ents.items.values_mut() {
            if e.dim != dim {
                continue;
            }
            // 物の位置は箱の真ん中（entities::ITEM_HALF）
            let ctr = e.pos;
            let feet = [e.pos[0], e.pos[1] - crate::game::entities::ITEM_HALF, e.pos[2]];
            if let Some((imp, dir)) = impact(terrain, feet, crate::game::entities::ITEM_HALF, (0.25, 0.25), ctr) {
                // 遮る物の後ろ（見えている割合 0）でも、モブと同じく 1 は受ける（BDS 1.26.70.3 12/24 bp/KaroEx3: 壁の後ろの石は 5 回目で消えた）
                if shared.tables.name(e.stack.id) != "minecraft:nether_star" {
                    e.health -= dmg_of(imp);
                    if e.health <= 0.0 {
                        burnt.push(e.rid);
                        continue;
                    }
                }
                if imp > 0.0 {
                    e.vel = [0, 1, 2].map(|i| e.vel[i] + dir[i] * imp);
                    e.on_ground = false;
                }
            }
        }
        // 経験値の玉は、スクリプト・クリスタルの爆発では飛ぶだけ（BDS 1.26.70.3 12/24 bp/KaroEx2: 強さ 2・横 1 でも残って 0.672 で飛ぶ。向きは中心から
        // 足元へ）。TNT・クリーパーの爆発では、届く範囲にあれば壁の後ろでも消える（bp/KaroTn4: TNT は横 7.4・クリーパーは横 5.9 も）
        let mut orbs_gone = vec![];
        for o in ents.orbs.list.values_mut().filter(|o| o.dim == dim) {
            if let Some((imp, dir)) = impact(terrain, o.pos, 0.125, (0.25, 0.25), o.pos) {
                if by_entity {
                    orbs_gone.push(o.rid);
                } else {
                    o.vel = [0, 1, 2].map(|i| o.vel[i] + dir[i] * imp);
                }
            }
        }
        burnt_orbs = orbs_gone;
        // 落ちているブロックは TNT と同じに、花火は経験値の玉と同じに飛ぶ（傷は受けない。BDS 1.26.70.3 12/24 bp/KaroEx3:
        // 強さ 2・横 3 の砂は 0.362・花火は 0.281。前はどちらも動かなかった）
        for f in falling.values_mut().filter(|f| f.dim == dim) {
            if let Some((imp, dir)) = impact(terrain, f.pos, 0.49, (0.98, 0.98), [f.pos[0], f.pos[1] + 0.49, f.pos[2]]) {
                f.vel = [0, 1, 2].map(|i| f.vel[i] + dir[i] * imp);
            }
        }
        for k in rockets.values_mut().filter(|k| k.dim == dim && k.attached.is_none()) {
            if let Some((imp, dir)) = impact(terrain, k.pos, 0.125, (0.25, 0.25), k.pos) {
                k.vel = [0, 1, 2].map(|i| k.vel[i] + dir[i] * imp);
            }
        }
        // 矢・投げた物は、スクリプトの爆発では、届く範囲にあれば遮る物の後ろでも消える（刺さった矢も飛んでいる矢も。bp/KaroEx3: 矢・雪玉・卵・
        // 瓶・ポーション・風のチャージ。強さ 2 で横 3.9 は消え、4.6 は残る。bp/KaroVh1: パールも消え、トライデントは残る）。火の玉は測れていないので
        // 前のまま。TNT・クリーパーの爆発では残って動きもしない（bp/KaroTn4 の矢。経験値の玉とは逆）
        let near = |p: [f32; 3]| !by_entity && (0..3).map(|i| (p[i] - from[i]).powi(2)).sum::<f32>().sqrt() <= reach;
        for a in arrows.values_mut().filter(|a| a.dim == dim && a.ex.trident.is_none() && a.ex.fireball == 0 && near(a.pos)) {
            a.age = 2_000_000;
        }
        for t in thrown.values_mut().filter(|t| t.dim == dim && near(t.pos)) {
            t.discard();
        }
    }
    for rid in burnt {
        if ents.items.remove(&rid).is_some() {
            crate::script::events::owner_gone(rid);
            out.broadcast(sessions, &pk::remove_actor(rid as i64), None);
            shared.ws.entity_tags.lock().unwrap().remove(&rid);
        }
    }
    for rid in burnt_orbs {
        ents.orbs.discard(sessions, out, rid, false);
    }
    if crate::script::events::explosion_wanted() {
        crate::script::events::exploded(shared, dim, script_src, &broken, &olds);
    }
    // 3. ブロックを消す（TNT は火をつける・ほかは 1/強さ でドロップ。BDS と同じ）
    if broken.is_empty() {
        return;
    }
    let Some(w) = shared.world() else { return };
    for (&b, &o) in broken.iter().zip(&olds) {
        crate::game::redstone::trip_cut(shared, dim, b, o, false);
    }
    let changes: Vec<([i32; 3], u32)> = broken.iter().map(|&b| (b, shared.air)).collect();
    // チェストなども壊れて中身が落ちる（BDS 1.26.70.3: 強さ 2.4 の爆発でチェストは 6 回中 6 回壊れた 12/22。前の KDS は壊さなかった）
    let bes = crate::game::blocks::replaced::with_be(shared, &broken);
    w.set_blocks(&changes, &shared.blocks, shared.air, shared.fallback_block);
    crate::script::kevents_blocks::post_all(kb_after);
    let drops_on = shared.body.gamerules.bool("dotiledrops");
    // ブロックはサブチャンクごとにまとめて送る（BDS と同じ UpdateSubChunkBlocks）。
    // TNT の爆発（tnt::tick）は、同じ tick の爆発の分を溜めて終わりに 1 回で送る（send_boom_blocks）
    match m.boom_blocks.as_mut() {
        Some(acc) => acc.extend(changes.iter().map(|&(p, r)| (dim, p, r))),
        None => {
            for p in pk::update_sub_chunk_blocks(&changes) {
                out.broadcast(sessions, &p, None);
            }
        }
    }
    // tntexplodes が false なら巻き込まれた TNT は火がつかずに壊れるだけ（ドロップもしない。BDS と同じ）
    let tnt_on = tnt::ignites(shared);
    // tntexplosiondropdecay（既定 false）が true なら、TNT の爆発も 1/強さ（12/22 BDS: 土 220 個 → 54 個）
    let all_drop = m.boom_tnt && !shared.body.gamerules.bool("tntexplosiondropdecay");
    let mut chain: Vec<[i32; 3]> = vec![];
    let mut pending: Vec<(crate::game::items::Stack, [f32; 3])> = vec![];
    let name_of = |r: u32| shared.blocks.by_hash(r).map(|x| x.name.as_str()).unwrap_or("");
    let decay = if all_drop { None } else { Some(power) };
    for (i, &b) in broken.iter().enumerate() {
        if bes.contains(&b) {
            // 中身は必ず落とす
            // 12/22 par-loot: ブロックエンティティのある物はブロック自身も減らない（強さ 2 でチェスト・かまど・焚き火が 256/256。items::blast_decay）
            let mut drops = if drops_on && !crate::game::blocks::bed_second_half(shared, b, olds[i], &broken) { shared.tables.drops_explosion(olds[i], name_of(olds[i]), decay, rng) } else { vec![] };
            crate::game::blocks::replaced::clear(sessions, shared, b, olds[i], true, &mut drops, out, ents, rng);
            pending.extend(drops.into_iter().map(|st| (st, [b[0] as f32 + 0.5, b[1] as f32 + 0.5, b[2] as f32 + 0.5])));
            continue;
        }
        if tnt::is_tnt(shared, olds[i]) {
            if tnt_on {
                chain.push(b);
            }
            continue;
        }
        // TNT（ブロック・トロッコ）の爆発は壊したブロックが全部落ちる。ほかは 1/強さ。道具は問わない（石も丸石を落とす）。
        // BDS 1.26.66 で確かめた（離した TNT 6 個で石 73 個 → 丸石 68 個。前の karo は 1/4 で、しかも道具なし扱いで石は何も落とさなかった）
        // 12/22 par-loot: 減るのはブロックごとの全部か無しかではなく、落とす物 1 個ずつ（スイカ・2 枚重ねのハーフは一部だけ落ちる）
        if drops_on && !crate::game::blocks::bed_second_half(shared, b, olds[i], &broken) {
            let drops = shared.tables.drops_explosion(olds[i], name_of(olds[i]), decay, rng);
            for st in drops {
                // 同じ物は 1 つにまとめる（1 つのスタックの上限まで。出る所は最初に壊したブロック。Java の Explosion と同じ形で、
                // BDS も 1 回の爆発の落とし物はまとめて出す: 100 個並べた TNT で 3,480 個が 288 体）
                let max = shared.tables.info(st.id).map(|x| x.max_count).unwrap_or(64) as u32;
                let mut st = st;
                for (have, _) in pending.iter_mut() {
                    if st.count == 0 {
                        break;
                    }
                    if have.same_kind(&st) && (have.count as u32) < max {
                        let n = (max - have.count as u32).min(st.count as u32);
                        have.count += n as u8;
                        st.count -= n as u8;
                    }
                }
                if st.count > 0 {
                    pending.push((st, [b[0] as f32 + 0.5, b[1] as f32 + 0.5, b[2] as f32 + 0.5]));
                }
            }
        }
    }
    for (st, p) in pending {
        ents.spawn_item(shared, sessions, out, st, p, [0.0, 0.1, 0.0], 10);
    }
    for b in chain {
        let fuse = tnt::chain_fuse(rng);
        tnt::spawn_chained(m, shared, sessions, out, rng, b, fuse);
    }
}

/// 帯電したクリーパーに倒されると落とす頭
fn head_of(id: &str) -> Option<&'static str> {
    Some(match id {
        "minecraft:zombie" => "minecraft:zombie_head",
        "minecraft:skeleton" => "minecraft:skeleton_skull",
        "minecraft:wither_skeleton" => "minecraft:wither_skeleton_skull",
        "minecraft:creeper" => "minecraft:creeper_head",
        "minecraft:piglin" => "minecraft:piglin_head",
        _ => return None,
    })
}

/// 着いた足場の (落下の傷にかける割合, 跳ね返りの割合)。BDS 1.26.70.3 で測った（12/22）: スライムは傷なしで同じ速さ・
/// ベッドは半分と 3/4・干し草は 1/5・ハチミツは半分。粉雪は傷なし
pub fn land_block(shared: &Shared, h: u32) -> (f32, f32) {
    match shared.blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:")).unwrap_or("") {
        "slime" => (0.0, 1.0),
        "bed" | "straw_bed" => (0.5, 0.75),
        "hay_block" => (0.2, 0.0),
        "honey_block" => (0.5, 0.0),
        "powder_snow" => (0.0, 0.0),
        _ => (1.0, 0.0),
    }
}

/// バニラのモブの damage_sensor のうち、条件のない死因ごとの決まり（BDS 1.26.70.3 の entities/*.json と実測 12/22）。None なら受けない
fn vanilla_sensor(id: &str, cause: &str, dmg: f32) -> Option<f32> {
    let n = id.strip_prefix("minecraft:").unwrap_or("");
    let r = match (n, cause) {
        ("iron_golem" | "magma_cube" | "ghast" | "happy_ghast" | "ender_dragon" | "bee" | "blaze" | "chicken", "fall") => 0.0,
        ("goat", "fall") => dmg - 10.0,
        ("camel", "fall") => dmg - 4.0,
        ("turtle" | "axolotl", "lightning") => dmg * 2000.0,
        // ウィッチは魔法の傷が 85% 減る（BDS で 3 → 0.45）
        ("witch", "magic") => dmg * 0.15,
        _ => dmg,
    };
    (r > 0.0).then_some(r)
}

/// 同じ tick・同じチャンクで煙と音を送る爆発の数
const BOOM_FX_PER_CHUNK: u8 = 3;

/// 溜めた爆発のブロックを送る（次元ごと・サブチャンクごとにまとめて。送り先は今までと同じ全員）
pub(super) fn send_boom_blocks(m: &mut Mobs, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let Some(acc) = m.boom_blocks.take() else { return };
    let mut dims: Vec<i32> = acc.iter().map(|x| x.0).collect();
    dims.sort_unstable();
    dims.dedup();
    for d in dims {
        let changes: Vec<([i32; 3], u32)> = acc.iter().filter(|x| x.0 == d).map(|x| (x.1, x.2)).collect();
        for p in pk::update_sub_chunk_blocks(&changes) {
            out.broadcast(sessions, &p, None);
        }
    }
}

/// 爆発の LevelEventGeneric 2026（ParticlesBlockExplosion）。中身は NBT の compound の中身だけ（頭の型と名前なし）:
/// originX/Y/Z・pos{i}x/y/z（壊したブロックの一部。BDS は 1〜3 割ほどしか入れない）・radius・size。
fn explosion_particles(c: [f32; 3], power: f32, broken: &[[i32; 3]], rng: &mut Rng) -> Vec<u8> {
    let mut nb = Compound::new();
    nb.insert("originX", Value::Float(c[0])).insert("originY", Value::Float(c[1])).insert("originZ", Value::Float(c[2]));
    let mut n = 0;
    for b in broken {
        if rng.f32() >= 0.17 {
            continue;
        }
        nb.insert(format!("pos{n}x"), Value::Float(b[0] as f32)).insert(format!("pos{n}y"), Value::Float(b[1] as f32)).insert(format!("pos{n}z"), Value::Float(b[2] as f32));
        n += 1;
    }
    nb.insert("radius", Value::Float(power)).insert("size", Value::Int(n));
    let body = nbt::to_bytes(Enc::Network, &nb);
    packet(pk::id5::LEVEL_EVENT_GENERIC, |w| {
        // 頭の 2 バイト（compound の型 10 と空の名前）を除く
        w.vari32(2026).bytes(&body[2..]);
    })
}

/// x.floor() as i32 と同じ（i32 に入る値で）。libm の floorf を呼ばない（爆発の光線は 1 回で数万歩、3 軸ずつ）
#[inline]
fn floor_i(x: f32) -> i32 {
    let i = x as i32;
    if (i as f32) > x { i - 1 } else { i }
}

/// プレイヤーのまわりに湧かせる。
/// 数はチャンクごとに 1 回だけ数え（モブの数に比例）、プレイヤーごとにはまわり 9×9 チャンクを足すだけ。
/// 自然湧きを試す組（0〜9。接続の番号で決まり、入っている間は変わらない）
fn spawn_slot(id: ConnId) -> u64 {
    id % 10
}

/// 1 列の湧ける床を集める（x, y, z, 水の中, 洞窟の水）。初めに地上（いちばん上が水なら水の中）、続けて人の高さ ±44 の洞窟の床を上から
fn column_floors(m: &mut Mobs, shared: &Shared, x: i32, z: i32, py: i32, rng: &mut Rng, out: &mut Vec<(i32, i32, i32, bool, bool)>) {
    let reach = nether_spawn::REACH as i32;
    let t = &mut m.terrain;
    let top = t.sky_top(shared, x, z);
    let mut y = top - 1;
    if t.is_water(shared, [x, top, z]) {
        // 水の中は水面だけでなく、水柱のどこでも（BDS 1.26.70.3 の海で、ドラウンドは水面から 9〜15 マス下の海底ちかくに湧いた。
        // 光は水で 1 マスごとに減るので、昼でも深いところは明るさ 7 以下。水面だけを見ていた KDS は夜しか湧かなかった）
        let mut floor = top;
        while top - floor < 48 && t.is_water(shared, [x, floor - 1, z]) {
            floor -= 1;
        }
        out.push((x, if top > floor { rng.range(floor, top - 1) } else { top }, z, true, false));
        y = floor - 1;
    } else if spawn::floor_at(t, shared, [x, top + 1, z]).is_some() && spawn::floor_ok(t, shared, [x, top, z]) && !t.is_water(shared, [x, top + 2, z]) {
        out.push((x, top + 1, z, false, false));
    }
    y = y.min(py + reach);
    let low = (py - reach).max(crate::world::terrain_gen::y_cur().0 + 1);
    while y >= low {
        // 洞窟の水（繁茂した洞窟の池など。spawns_underground と spawns_underwater の両方の条件＝ウーパールーパー・熱帯魚・
        // 鍾乳洞のドラウンド）: その水の底のマス（下のブロックが粘土か、などを spawn_rules で見る）
        if t.is_water(shared, [x, y, z]) {
            while y > low && t.is_water(shared, [x, y - 1, z]) {
                y -= 1;
            }
            out.push((x, y, z, true, true));
        } else if spawn::floor_at(t, shared, [x, y, z]).is_some() && spawn::floor_ok(t, shared, [x, y - 1, z]) && !t.is_water(shared, [x, y + 1, z]) {
            out.push((x, y, z, false, false));
        }
        y -= 1;
    }
}

/// players: この tick に試す人（組）。all: 同じ次元の全員（近くに人がいるかを見る）
fn natural_spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, sky: i32, tick_dist: i32) {
    if players.is_empty() {
        return;
    }
    // 全体の上限 200（Bedrock の global mob cap）
    if m.spawn_full() {
        return;
    }
    let t = tables();
    // population（spawn_rules の population_control。表の無い種類は数えない: nether_spawn::population）
    let pop_of = |def: usize| nether_spawn::population(t, &t.defs[def].id);
    // チャンクごとのモブ（種類・洞窟か・population の番号）。population の名前は pops に 1 度だけ引いて番号にする
    let mut pops: Vec<&'static str> = vec![];
    let mut per_chunk: crate::game::redstone::kind::Map<(i32, i32), Vec<(usize, bool, usize)>> = Default::default();
    for mb in m.list.values() {
        if mb.dim == 0 && mb.dead.is_none() {
            let pop = pop_of(mb.def);
            let pi = match pops.iter().position(|&x| x == pop) {
                Some(i) => i,
                None => {
                    pops.push(pop);
                    pops.len() - 1
                }
            };
            per_chunk.entry(mb.chunk()).or_default().push((mb.def, mb.cave, pi));
        }
    }
    // 人ごとの数え（数は少ないので並べて探す。人ごとに HashMap を作らない）
    let mut count: Vec<((usize, bool), i32)> = vec![];
    let mut by_def: Vec<((usize, bool), i32)> = vec![];
    fn bump<K: PartialEq>(v: &mut Vec<(K, i32)>, k: K) {
        match v.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => v.push((k, 1)),
        }
    }
    // 試す列はチャンクごとに 1 tick 11/2000（nether_spawn::columns）。1 列で、地上を 1 回と、その下の床ごとに洞窟を 1 回ずつ試す
    // （minecraft.wiki Mob_spawning の Cluster spawning: "first attempt to spawn surface mobs, then attempt to spawn cave mobs"・
    // "Cave spawn attempts continue until the Y coordinate reaches the world bottom"）。前は人ごとに 1 秒 2 か所、地上か洞窟かを半々で 1 か所だけで、
    // 地下にいると 44 より遠い地上にも湧き、近くの洞窟は BDS 1.26.70.3 の半分しか湧かなかった（12/23）
    let mut tries: Vec<(i32, i32, i32, bool, bool)> = vec![];
    for p in players {
        for (x, z) in nether_spawn::columns(p, all, rng, tick_dist, nether_spawn::REACH) {
            if !nether_spawn::in_reach(all, x, z, nether_spawn::REACH) {
                continue;
            }
            m.spawn_why[0] += 1;
            let before = tries.len();
            column_floors(m, shared, x, z, p.feet[1].floor() as i32, rng, &mut tries);
            if tries.len() == before {
                m.spawn_why[2] += 1;
            }
        }
    }
    for (x, y, z, water, cave_water) in tries {
        let top = m.terrain.sky_top(shared, x, z);
        // 雪の層の上なら、その上面へ出す（spawn::stand）
        let up = if water { 0.0 } else { spawn::snow_top(&mut m.terrain, shared, [x, y, z]).unwrap_or(0.0) };
        let here = [x as f32 + 0.5, y as f32 + up, z as f32 + 0.5];
        let nearest = nether_spawn::nearest(all, here);
        if !(nether_spawn::NEAR..=nether_spawn::REACH).contains(&nearest) {
            m.spawn_why[3] += 1;
            continue;
        }
        // 湧くチャンクのまわり 9×9 チャンクの中の数（population ごと・地上/洞窟、種類ごと・地上/洞窟）
        let (pcx, pcz) = (x >> 4, z >> 4);
        count.clear();
        by_def.clear();
        for cx in pcx - 4..=pcx + 4 {
            for cz in pcz - 4..=pcz + 4 {
                for &(def, cave, pi) in per_chunk.get(&(cx, cz)).into_iter().flatten() {
                    bump(&mut count, (pi, cave));
                    bump(&mut by_def, (def, cave));
                }
            }
        }
        let count_of = |pop: &str, cave: bool| -> i32 {
            let Some(pi) = pops.iter().position(|&x| x == pop) else { return 0 };
            count.iter().find(|x| x.0 == (pi, cave)).map_or(0, |x| x.1)
        };
        let is_surface = (water && !cave_water) || y > top;
        let (sky_raw, block_l) = match shared.world_in(0) {
            Some(w) => m.light[0].at(shared, w, [x, y, z]),
            None => (if y > top { 15 } else { 0 }, 0),
        };
        let sky_l = spawn::sky_now(sky_raw, sky);
        // 敵は ブロックの光 0 のときだけ（1.18 からの Bedrock）
        let light = sky_l.max(block_l);
        // 試練の間の中では敵が自然に湧かない（Java/統合版 1.21: 試練の間の部品の中は敵の自然湧きなし。湧くのはトライアルスポナーからだけ）。
        // 移る前（BDS が作った）のチャンクは KDS の地形生成と構造物の場所が合うとは限らないので、ブロックで見る:
        // トライアルスポナー・保管庫から 横 20・高さ 12 以内を試練の間とみなす（12/17 運営「チャンバー内なのに普通のモブが湧いてます」。範囲は Claude が決めた値）
        let in_trial = m.newworld.spots.at.iter().any(|((d, q), k)| *d == 0 && matches!(k, spots::Kind::Spawner | spots::Kind::Vault) && (q[0] - x).abs() <= 20 && (q[2] - z).abs() <= 20 && (q[1] - y).abs() <= 12);
        let cap_of = |pop: &str| -> i32 {
            match (pop, is_surface) {
                ("monster", true) => 8,
                ("monster", false) => 16,
                ("animal", true) => 4,
                // 地下の水の動物（ヒカリイカの spawn_rules は animal・spawns_underground・spawns_underwater）
                ("animal", false) if water => 4,
                ("water_animal", _) => 5,
                ("ambient", false) => 2,
                _ => 0,
            }
        };
        let caps_ok = |pop: &str| -> bool {
            if pop == "monster" && (in_trial || block_l > 0) {
                return false;
            }
            count_of(pop, !is_surface) < cap_of(pop)
        };
        let density = |def: usize| by_def.iter().find(|x| x.0 == (def, !is_surface)).map_or(0, |x| x.1);
        let biome = shared.world_in(0).and_then(|w| m.light[0].biome(shared, w, [x, y, z])).and_then(spawn::tags_of);
        // スライム（スライムチャンクの y<40・夜の沼。slime.rs）: 敵の上限だけ見る（明るさはスライムチャンクでは問わない）
        if difficulty > 0 && !water && !in_trial && count_of("monster", !is_surface) < if is_surface { 8 } else { 16 } {
            let swamp = biome.is_some_and(|b| b.iter().any(|t| t == "swamp" || t == "mangrove_swamp"));
            let time = shared.time.load(std::sync::atomic::Ordering::Relaxed);
            if slime::spawn_ok(x, y, z, light, swamp, time, rng) {
                if let Some(def) = t.by_id.get("minecraft:slime").copied() {
                    // karo の entitySpawn（before）: 取消すると湧かない（script/kevents_dmg.rs）
                    if crate::script::kevents_dmg::spawn_before(def, here, crate::game::dim::current(), "Natural") {
                        continue;
                    }
                    let rid = m.spawn(shared, def, here, rng.f32() * 360.0, false);
                    if let Some(mb) = m.list.get_mut(&rid) {
                        mb.cave = !is_surface;
                        mb.on_ground = true;
                    }
                    m.spawn_why[5] += 1;
                    if dbg() {
                        eprintln!("モブ: スライム（大きさ {}）を湧かせた {:?} {}", m.list.get(&rid).map(|x| x.variant).unwrap_or(0), [x, y, z], if swamp { "沼" } else { "スライムチャンク" });
                    }
                    continue;
                }
            }
        }
        let spot = spawn::Spot { p: [x, y, z], surface: is_surface, water, light, difficulty, biome, player_dist: nearest };
        let Some(pick) = spawn::choose(t, &mut m.terrain, shared, &spot, &caps_ok, &density, rng) else {
            m.spawn_why[4] += 1;
            if dbg() {
                let named: Vec<(&str, bool, i32)> = count.iter().map(|((pi, cave), n)| (pops[*pi], *cave, *n)).collect();
                eprintln!("モブ: 合うモブが無い {:?} 地上 {is_surface} 明るさ 空 {sky_l}（生 {sky_raw}）ブロック {block_l} 数 {named:?} バイオーム {:?}", [x, y, z], biome);
            }
            continue;
        };
        m.spawn_why[5] += 1;
        let mut n = 0;
        // 馬・熱帯魚の群れは同じ見た目（herd の出来事 make_white など。1 体めに合わせる）
        let mut look: Option<(i32, i32, i32, i32)> = None;
        if !water && !spawn::roomy(&mut m.terrain, shared, &t.defs[pick.def], [x, y, z], up) {
            m.spawn_why[4] += 1;
            continue;
        }
        // 水の中は水の量を見る。陸はこの床に湧ける（column_floors）
        if water && !wet_volume(&mut m.terrain, shared, [x, y, z], if cave_water { 8 } else { 14 }) {
            continue;
        }
        // 群れは上限の残りまで（12/23 BDS 1.26.70.3: コウモリの群れは表では 8 だが、上限 2 のとおり 2 体ずつ）
        let pop = pop_of(pick.def);
        if !nether_spawn::under_cap(cap_of(pop) - count_of(pop, !is_surface), cap_of(pop), rng) {
            m.spawn_why[4] += 1;
            continue;
        }
        let herd = pick.n.min(cap_of(pop) - count_of(pop, !is_surface)).max(1);
        let pi = {
            pops.iter().position(|&x| x == pop).unwrap_or_else(|| {
                pops.push(pop);
                pops.len() - 1
            })
        };
        // 群れは全員が同じ場所に出る（12/23 BDS 1.26.70.3: ゾンビ・スケルトンの 2〜4 体が同じ座標。nether_spawn.rs の herd_spawn と同じ）
        let at = here;
        for i in 0..herd {
            if crate::script::kevents_dmg::spawn_before(pick.def, at, crate::game::dim::current(), "Natural") {
                continue;
            }
            let kind = pick.def_at(t, rng);
            let rid = if pick.born_after.is_some_and(|k| i >= k) { m.spawn_ex(shared, kind, at, rng.f32() * 360.0, false, Some("minecraft:entity_born")) } else { m.spawn(shared, kind, at, rng.f32() * 360.0, false) };
            if let Some(mb) = m.list.get_mut(&rid) {
                if matches!(mb.def().id.as_str(), "minecraft:horse" | "minecraft:tropicalfish") {
                    let l = *look.get_or_insert((mb.variant, mb.mark, mb.color, mb.color2));
                    (mb.variant, mb.mark, mb.color, mb.color2) = l;
                }
                mb.cave = !is_surface;
                mb.on_ground = !water;
            }
            per_chunk.entry((x >> 4, z >> 4)).or_default().push((pick.def, !is_surface, pi));
            n += 1;
        }
        if dbg() && n > 0 {
            let bname = biome.map(|b| b.join(",")).unwrap_or_else(|| "?".into());
            eprintln!("モブ: {} を {n} 体 湧かせた {:?} 地上 {is_surface} 水 {water} 明るさ 空 {sky_l} ブロック {block_l} バイオーム [{bname}]", t.defs[pick.def].id, [x, y, z]);
        }
    }
}

/// 水のモブを湧かせる所の周り（3×3×3）に水が十分あるか。薄い水たまり・水を含んだ階段やハーフブロックの中・細い流れには湧かせない
/// （12/16 運営「魚が水じゃない場所にスポーンする」）
/// 洞窟の水（min 8）は浅い池が多いので、水の底で横 3×3 ほどの水があればよい（繁茂した洞窟の池は深さ 1〜2）
fn wet_volume(t: &mut Terrain, shared: &Shared, q: [i32; 3], min: i32) -> bool {
    let mut n = 0;
    for dx in -1..=1 {
        for dy in -1..=1 {
            for dz in -1..=1 {
                if t.is_water(shared, [q[0] + dx, q[1] + dy, q[2] + dz]) {
                    n += 1;
                }
            }
        }
    }
    n >= min
}

/// チャンクがワールドにあるか（地形生成がまだなら false）。ワールドが無ければ true（読むものも無い）
struct UsGuard(std::time::Instant);
impl Drop for UsGuard {
    fn drop(&mut self) {
        LOAD_US[2].fetch_add(self.0.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    }
}
fn scopeguard_us(t: std::time::Instant) -> UsGuard {
    UsGuard(t)
}

/// 読み込みの内訳（マイクロ秒の合計。重かったときに記録へ出して 0 に戻す）: BDS の絵画など・宝の表・チャンクがあるかの調べ
static LOAD_US: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// 書けなかったチャンクを 1 回だけ知らせる（stray が毎秒書き直すので）
fn store_fail_first(d: i32, cx: i32, cz: i32) -> bool {
    static SEEN: std::sync::Mutex<Option<HashSet<(i32, i32, i32)>>> = std::sync::Mutex::new(None);
    SEEN.lock().unwrap().get_or_insert_with(HashSet::new).insert((d, cx, cz))
}

fn chunk_ready(shared: &Shared, cx: i32, cz: i32) -> bool {
    let Some(w) = shared.world() else { return true };
    let t = std::time::Instant::now();
    let _g = scopeguard_us(t);
    w.has_chunk(crate::world::bedrock::ChunkPos { x: cx, z: cz, dim: crate::game::dim::current() }, &shared.blocks, shared.fallback_block)
}


#[cfg(test)]
mod generic_baby_tests {

    #[test]
    fn cure_fields_bds_and_old_karo() {
        use super::{cure_of, karo_key};
        use crate::proto::nbt::{Compound, Value};
        // BDS から持ってきた村人（資源2 に多い形）: 欄をそのまま読む
        let mut c = Compound::default();
        c.insert("LowTierCuredDiscount", Value::Int(-25));
        c.insert("HighTierCuredDiscount", Value::Int(0));
        assert_eq!(cure_of(&c), [-25, 0]);
        assert!(!karo_key("NearbyCuredDiscount") && karo_key("LowTierCuredDiscount") && karo_key("HighTierCuredDiscount"));
        // 12/13 までの KDS が書いた KaroCured だけ: 1 回治したのと同じ
        let mut k = Compound::default();
        k.insert("KaroCured", Value::Byte(2));
        assert_eq!(cure_of(&k), [-25, -20]);
        // 両方: 強いほう
        c.insert("KaroCured", Value::Byte(1));
        assert_eq!(cure_of(&c), [-25, -20]);
        // 何もない
        assert_eq!(cure_of(&Compound::default()), [0, 0]);
    }

    /// 定義の確率で子供になるモブ（コードで決めているモブが入っていないこと）
    #[test]
    fn who_gets_the_generic_baby_roll() {
        let t = super::tables();
        let mut ids: Vec<&str> = t.defs.iter().filter(|d| super::generic_baby(d) && d.baby.is_some()).map(|d| d.id.trim_start_matches("minecraft:")).collect();
        ids.sort();
        eprintln!("定義の確率で子供になる: {ids:?}");
        for must in ["cow", "pig", "sheep", "chicken", "horse", "donkey", "llama"] {
            assert!(ids.contains(&must), "{must} が入っていない: {ids:?}");
        }
        for not in ["wolf", "cat", "ocelot", "zombie", "husk", "villager_v2", "rabbit"] {
            assert!(!ids.contains(&not), "{not} が入っている");
        }
    }
}


#[cfg(test)]
mod despawn_tests {
    /// 遠いとすぐ消える距離: シミュレーション距離 4 では 44、6 以上は 128。魚の 40・ゾグリンの 54 は縮まない。名札つきなどは距離 4 でも 128
    #[test]
    fn far_limit_by_simulation_distance() {
        let t = super::tables();
        let far = |id: &str, sim: i32, keep: bool| super::despawn_far(t.defs.iter().find(|d| d.id == id).unwrap(), sim, keep);
        for (id, near, wide) in [("minecraft:zombie", 44.0, 128.0), ("minecraft:cod", 40.0, 40.0), ("minecraft:zoglin", 54.0, 54.0)] {
            assert_eq!((far(id, 4, false), far(id, 6, false), far(id, 4, true)), (near, wide, wide), "{id}");
        }
        // 行商人・ヴィンディケーター・エヴォーカーは、距離では消えない
        let stays = |id: &str| super::stays_far(t.defs.iter().find(|d| d.id == id).unwrap());
        assert!(["minecraft:wandering_trader", "minecraft:vindicator", "minecraft:evocation_illager"].iter().all(|i| stays(i)));
        assert!(!["minecraft:zombie", "minecraft:pillager", "minecraft:cow"].iter().any(|i| stays(i)));
    }
}

#[cfg(test)]
mod store_fail_tests {
    /// #1388: 書けなかったチャンクは 1 回だけ知らせる（毎秒の書き直しで同じ行を出さない）
    #[test]
    fn store_fail_reports_once_per_chunk() {
        assert!(super::store_fail_first(0, 8488, 8217));
        assert!(!super::store_fail_first(0, 8488, 8217));
        assert!(super::store_fail_first(1, 8488, 8217));
    }
}

#[cfg(test)]
mod cactus_tests {
    use super::cactus_cells;
    /// 足もと −0.2 のマス: 空のコンポスター（+0.125）・中身 1（+0.1875）はサボテンのマス、中身 2（+0.3125）は上のマス（BDS 1.26.70.3 の実測と同じ分かれ目）
    #[test]
    fn cactus_under_threshold() {
        let under = |y: f32| (y - 0.2).floor() as i32;
        assert_eq!(under(121.0), 120);
        assert_eq!(under(121.125), 120);
        assert_eq!(under(121.1875), 120);
        assert_eq!(under(121.3125), 121);
        assert_eq!(under(121.375), 121);
    }
    /// 体の箱がかかるマス: 真ん中のニワトリ（幅 0.4）は 1 列・押し付けて隣のマスに 0.05 入れば隣も
    #[test]
    fn cactus_cells_box() {
        let c = cactus_cells([0.5, 121.125, 0.5], 0.4, 0.7);
        assert_eq!(c, vec![[0, 121, 0]]);
        let c = cactus_cells([1.25, 64.0, 0.5], 0.6, 1.0);
        assert!(c.contains(&[0, 64, 0]) && c.contains(&[1, 64, 0]) && !c.iter().any(|q| q[1] == 63 || q[1] == 65));
    }
}

#[cfg(test)]
mod owner_gone_tests {
    use super::*;
    use crate::script::events::GONE_SEEN;

    /// 動的プロパティを捨てる（owner_gone）のは本当に消えたときだけ。チャンクの手放し・止めるときの保存では、戻ってくるモブの分を捨てず、
    /// 読み直しても同じ番号（＝同じ持ち主）で出る
    #[test]
    fn only_really_gone_mobs() {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        let mut sh = Shared::new(None, cfg);
        let root = std::env::temp_dir().join(format!("karo-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("region")).unwrap();
        std::fs::write(root.join("kwf.json"), r#"{"format":"kwf","version":1,"source":"new"}"#).unwrap();
        let w = crate::world::source::KwfWorld::open(&root, &sh.blocks).unwrap();
        assert!(w.install_generated(crate::world::bedrock::ChunkPos { x: 0, z: 0, dim: 0 }, vec![(4, vec![sh.air; 4096], None)], vec![0; 512], &sh.blocks, sh.fallback_block));
        sh.worlds = (0..crate::game::dim::SLOTS).map(|s| w.in_dim(crate::game::dim::of_slot(s))).collect();
        let (mut m, mut out, items) = (Mobs::default(), Outbox::new(), ItemMap::new());
        let gone = || GONE_SEEN.with(|g| std::mem::take(&mut *g.borrow_mut()));
        let ids = |m: &Mobs| {
            let mut v: Vec<u64> = m.list.keys().copied().collect();
            v.sort_unstable();
            v
        };
        let mut put = |m: &mut Mobs, n: &str, keep: bool| m.spawn(&sh, tables().find(n).unwrap(), [8.5, 70.0, 8.5], 0.0, keep);
        let kept: Vec<u64> = ["minecraft:wolf", "minecraft:armor_stand", "minecraft:villager_v2", "minecraft:minecart", "minecraft:npc"].iter().map(|n| put(&mut m, n, true)).collect();
        let wild = put(&mut m, "minecraft:zombie", false);
        let _ = gone();
        // 止める・入れ替える・1 分ごとの保存: 消えない。記録に書かれない物だけが lost_at_stop に出る
        m.save_all(&sh, &items);
        assert!(gone().is_empty());
        assert_eq!(m.lost_at_stop(), [wild]);
        // 手放す: 書いたモブは残し、書かなかったモブだけ捨てる
        m.store_chunk(&sh, 0, 0, true, true, &items, &mut out);
        assert!(m.list.is_empty());
        assert_eq!(gone(), [wild]);
        // 読み直す（同じ本体・次の本体のどちらも記録から）: 同じ番号
        m.load_chunk(&sh, 0, 0);
        assert_eq!(ids(&m), kept);
        let mut next = Mobs::default();
        next.load_chunk(&sh, 0, 0);
        assert_eq!(ids(&next), kept);
        assert!(gone().is_empty());
        // 本当に消す
        m.remove(&sh, kept[0], &mut out);
        assert_eq!(gone(), [kept[0]]);
        // 倒れて体が残っている間に手放したモブは、記録に書かれないので戻らない
        m.list.get_mut(&kept[1]).unwrap().dead = Some(1);
        m.store_chunk(&sh, 0, 0, true, true, &items, &mut out);
        assert_eq!(gone(), [kept[1]]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 前の本体から引き継いだ落とし物は、手元の記録だけから出す（held_items）
#[cfg(test)]
mod held_item_tests {
    use super::*;
    use crate::game::items::Stack;

    #[test]
    fn record_of_a_held_item_is_not_used() {
        let _ = crate::data::vanilla();
        let mut sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let root = std::env::temp_dir().join(format!("karo-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("region")).unwrap();
        std::fs::write(root.join("kwf.json"), r#"{"format":"kwf","version":1,"source":"new"}"#).unwrap();
        let w = crate::world::source::KwfWorld::open(&root, &sh.blocks).unwrap();
        assert!(w.install_generated(crate::world::bedrock::ChunkPos { x: 0, z: 0, dim: 0 }, vec![(4, vec![sh.air; 4096], None)], vec![0; 512], &sh.blocks, sh.fallback_block));
        sh.worlds = (0..crate::game::dim::SLOTS).map(|s| w.in_dim(crate::game::dim::of_slot(s))).collect();
        let (sessions, mut out, file) = (HashMap::new(), Outbox::new(), root.join("handoff-test.nbt"));
        let id = sh.tables.by_name("minecraft:diamond").unwrap().id;
        let mut a = Entities::default();
        for (x, n) in [(4.5, 3), (9.5, 5)] {
            a.spawn_item(&sh, &sessions, &mut out, Stack { id, meta: 0, count: n, block_rid: 0, nbt: None, stack_id: 0 }, [x, 70.0, 8.5], [0.0; 3], 10);
        }
        let first = *a.items.iter().find(|(_, e)| e.stack.count == 3).unwrap().0;
        // 入れ替え: 記録と引き継ぎのファイルの両方に書き、次の本体は同じ番号で受け取る
        a.mobs.save_all(&sh, &a.items);
        let mut next = || {
            a.handoff_save(&file, &sh, true, &[]).unwrap();
            let mut n = Entities::default();
            assert_eq!(n.handoff_load(&file, &sh, &mut vec![]), 2);
            n
        };
        let found = |m: &Mobs| m.found_items.iter().map(|(_, c)| c.compound("Item").and_then(|i| i.int("Count")).unwrap_or(0)).collect::<Vec<_>>();
        // 出るのは手元にある分だけ
        for (gone, merged, total) in [(false, false, 8), (true, false, 5), (true, true, 8)] {
            let mut b = next();
            if gone {
                b.items.remove(&first);
            }
            if merged {
                b.items.values_mut().for_each(|e| e.stack.count += 3);
            }
            b.mobs.load_chunk(&sh, 0, 0);
            for (_, c) in std::mem::take(&mut b.mobs.found_items) {
                b.restore_item(&sh, &sessions, &mut out, &c);
            }
            assert_eq!(b.items.values().map(|e| e.stack.count as i32).sum::<i32>(), total);
        }
        // 手放した物は、記録から戻る
        let mut c = next();
        assert_eq!(c.mobs.store_chunk(&sh, 0, 0, true, false, &c.items, &mut out).len(), 2);
        c.items.clear();
        c.mobs.load_chunk(&sh, 0, 0);
        assert_eq!(found(&c.mobs).len(), 2);
        // 止めるときに書く記録も、手元にある分だけ
        let mut d = next();
        d.items.remove(&first);
        d.mobs.save_all(&sh, &d.items);
        let mut e = Entities::default();
        e.mobs.load_chunk(&sh, 0, 0);
        assert_eq!(found(&e.mobs), [5]);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 経験値オーブ・落ちるブロック・効果の雲・エンダーアイがエンティティとして見える（BDS 1.26.70.3 12/23・bp/OpVa〜OpVd）
#[cfg(test)]
mod entvis_tests {
    use super::*;
    use crate::game::xp::ORB_ID;
    use crate::script::events::GONE_SEEN;

    #[test]
    fn orbs_and_light_entities_are_seen() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let (mut ents, sessions, mut out, mut rng) = (Entities::default(), HashMap::new(), Outbox::new(), Rng::new());
        let gone = || GONE_SEEN.with(|g| std::mem::take(&mut *g.borrow_mut()));
        let _ = gone();
        // spawnEntity・/summon のオーブは経験値 1 の本物
        let r = ents.orbs.spawn_one(&sh, &sessions, &mut out, [1.5, 70.0, 2.5], 1, &mut rng);
        assert_eq!(ents.orbs.list[&r].value, 1);
        let p = ents.proj(r).unwrap();
        assert_eq!((p.ty, p.pos, p.body()), (ORB_ID, [1.5, 70.0, 2.5], (0.25, 0.25)));
        assert!(p.has_family("inanimate") && !p.has_family("projectile") && p.blank_name());
        // モブの数・飛び道具の並びには混ざらない
        assert!(ents.mobs.list.is_empty() && ents.mobs.proj_ids().is_empty());
        // 動かすと速さは 0
        assert!(ents.orbs.set_vel(r, [0.0, 1.0, 0.0]) && ents.orbs.teleport(&sessions, &mut out, r, [5.5, 71.0, 2.5]));
        assert_eq!((ents.proj(r).unwrap().pos, ents.proj(r).unwrap().vel), ([5.5, 71.0, 2.5], [0.0; 3]));
        // タグの覚えは消えたら忘れる
        assert!(!ents.orbs.list.any_tagged());
        ents.orbs.list.mark(r);
        ents.orbs.list.mark(r + 1000);
        assert!(ents.orbs.list.any_tagged());
        // 消す道はどれも持ち物（動的プロパティ・タグ）を捨てる
        assert!(ents.proj_remove(&sessions, &mut out, r, true));
        assert!(ents.proj(r).is_none() && !ents.orbs.list.any_tagged());
        assert_eq!(gone(), [r]);
        let q = ents.orbs.spawn_one(&sh, &sessions, &mut out, [0.0; 3], 3, &mut rng);
        ents.orbs.list.remove(&q);
        assert_eq!(gone(), [q]);
        assert!(ents.orbs.list.remove(&q).is_none() && gone().is_empty());
        // 効果の雲
        cloud::spawn(&mut ents.mobs, &sh, &sessions, &mut out, [8.5, 70.0, 8.5], 0);
        let c = ents.mobs.proj_ids()[0];
        let p = ents.proj(c).unwrap();
        assert_eq!((p.ty, p.body(), p.has_family("inanimate")), ("minecraft:area_effect_cloud", (0.6, 1.8), false));
        assert_eq!(ents.mobs.lost_at_stop(), [c]);
        assert!(ents.proj_remove(&sessions, &mut out, c, false) && ents.mobs.clouds.is_empty());
        assert_eq!(gone(), [c]);
    }
}

/// 置くブロックの当たり箱が、モブ・防具立て・乗り物・火のついた TNT の体に重なるか（重なれば置けない。人は players::player_inside_at）。
/// BDS 1.26.70.3 で 30 種を測った（12/23 par KaroOpMb）: 上の物はどれも止め、矢・雪玉・落ちている物・オーブ・雷は止めない。
/// 当たり箱の無いブロック（たいまつ・レール・感圧板など）と、足場・ベッドは重なっても置ける。薄いカーペット・下付きハーフは置けない。
/// 触れているだけは重ならない（BDS は 0.02 で置けない・0 で置ける。間は測っていない）。minecraft.wiki/w/Entity にも同じ一般則がある
pub fn blocks_placing(mobs: &Mobs, p: [i32; 3], rid: u32, shared: &Shared) -> bool {
    // 0.015: アドオンの設備の核（mc:industrial_*_core）は 1.02 角で、隣のマスへ 0.01 はみ出す。隣に置けなくしない
    const E: f32 = 0.015;
    let boxes = shared.tables.boxes(rid, shared.air);
    if boxes.is_empty() || matches!(crate::game::blocks::state::name(&shared.blocks, rid).trim_start_matches("minecraft:"), "scaffolding" | "bed" | "straw_bed") {
        return false;
    }
    let d = crate::game::dim::current();
    let hit = |a: [f32; 6]| boxes.iter().any(|b| (0..3).all(|i| a[i + 3] - E > p[i] as f32 + b[i] && a[i] + E < p[i] as f32 + b[i + 3]));
    // 体の大きいモブ（ガスト・ドラゴン）でも届く荒い絞り込み
    let near = |q: [f32; 3]| (q[0] - p[0] as f32).abs() < 12.0 && (q[2] - p[2] as f32).abs() < 12.0;
    mobs.list.values().any(|m| {
        if m.dim != d || m.dead.is_some() || m.hang.is_some() || !near(m.pos) {
            return false;
        }
        let (w, h) = m.size();
        // アドオンのペット・球（0.01 角）と文字（0.001 角）は数えない: 持ち主について回り、足元に置けなくなる
        w > 0.05 && h > 0.05 && hit(physics::aabb([m.pos[0], m.pos[1] - m.base_off(), m.pos[2]], w, h))
    }) || mobs.tnt.values().any(|t| t.dim == d && near(t.pos) && hit(physics::aabb(t.pos, 0.98, 0.98)))
}
