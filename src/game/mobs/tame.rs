//! 飼える動物（12/7 mobs3）: オオカミ・ネコ・ヤマネコ・オウム。値は BDS 1.26.66 の entities/*.json から。
//!
//! - オオカミ: 骨で 33% なつく（on_tame: 首輪 14・体力 40・攻撃 4・座れる・染められる・鎧）。触ると座る/立つ。
//!   野生は 16 以内の羊・ウサギ・キツネ・スケルトン類・陸の子ガメを狙い（狙うと怒る: 赤い目・25 秒・20 以内の野生のオオカミにも）、
//!   24 以内のラマから 42% で逃げる。殴られたら殴った人を狙う。飛びかかる（2〜4・0.4）。
//!   飼ったものは飼い主に付いて行き（10 から 2 まで）・12 より離れるとそばへ跳ぶ・飼い主を殴ったモブ/飼い主が殴ったモブを狙う・
//!   16 以内のスケルトン類を狙う。骨や肉を持った人を首をかしげて見る（Interested）。水から出ると体を振る（Shaking 2 秒）。
//!   肉で回復（healable の量）・満タンなら恋。オオカミの鎧（付ける・ハサミで外す・座っている時に甲羅で 8 直す）は傷を全部受ける。
//!   体力は UpdateAttributes で送る（尻尾の高さ）。
//! - ネコ: 魚・鮭で 33% なつく（首輪 14・体力 20）。野生は 10 以内の人から逃げ（魚を持っていれば寄る）、8 以内のウサギ・陸の子ガメを
//!   忍び寄って（0.6）4 から走って（1.33）殴る（4）。飼ったものは座る/立つ・付いて行く（10/2）・12 でそばへ。
//!   飼い主がベッドで寝ると 10 以内なら寝床へ行って一緒に寝る（Sleeping）。朝に起きると 70% で cat_gift の物を飼い主のそばに落とす。
//! - ヤマネコ: 魚・鮭で 33% 信頼（Trusting。逃げなくなり、繁殖する）。8 以内のニワトリ・陸の子ガメを狩る（3）。
//! - クリーパーは 6 以内のネコ・ヤマネコから（1.2）、ファントムは 16 以内から逃げる（avoid_mob_type。ai::think の逃げる）。
//! - オウム: 種で 33% なつく。座る/立つ・付いて行く（5/1）・12 でそばへ。飼った/座っていないオウムは 2 以内の人の肩へ乗る
//!   （find_mount・start_delay 5 秒。SetActorLink・席は player.json の rideable: 右 0.4・左 −0.4）。人が落ちる（0.5 より）・
//!   水の中・飛ぶ・眠る・死ぬ・殴られると降りる。ジュークボックスが鳴っている 3.5 以内で踊る（Dancing）。
//!   20 以内の敵の声をまねる（1/400 tick）。クッキーをあげると致死毒 50 秒（fatal_poison で死ぬ）。
//!
//! 飼い主は保存では鍵（XUID か名前から作った数。OwnerNew）、metadata の Owner は今の runtime id（X::owner_rid）。

use super::ai::{self, Ctx};
use super::newmob::{set_flag, Act, Special};
use super::*;
use std::sync::Mutex;

pub const F_SITTING: u32 = 24;
pub const F_ANGRY: u32 = 25;
pub const F_INTERESTED: u32 = 26;
pub const F_SHAKING: u32 = 40;
pub const F_DANCING: u32 = 51;
pub const F_SLEEPING: u32 = 76;

/// オウムの状態（X::st）: 肩に乗っている
const ST_SHOULDER: u8 = 7;
/// ネコの状態: 寝床へ・寝ている
const ST_TO_BED: u8 = 1;
const ST_IN_BED: u8 = 2;

fn tame_sp(sp: Special) -> bool {
    matches!(sp, Special::Wolf | Special::Cat | Special::Ocelot | Special::Parrot)
}

/// 表の手直し（newmob::fix_def から）
pub fn fix_def(d: &mut MobDef) {
    match d.special {
        Special::Wolf => {
            d.attack = 3.0;
            d.melee_speed = 1.0;
            d.panic = 1.25;
        }
        Special::Cat | Special::Ocelot => {
            d.attack = if d.special == Special::Cat { 4.0 } else { 3.0 };
            d.melee_speed = 1.0;
        }
        Special::Parrot => {
            d.flies = true;
            d.gravity = false;
            d.stroll = 1.0;
            d.speed = d.speed.max(0.4);
        }
        _ => super::critters::fix_def(d),
    }
}

/// 飼ったときの表（体力・攻撃が変わる: wolf_tame + wolf_increased_max_health・cat_tame・ocelot_tame）。種類ごとに 1 つ作って使い回す
fn tamed_def(def: usize) -> &'static MobDef {
    static C: Mutex<Option<HashMap<usize, &'static MobDef>>> = Mutex::new(None);
    let mut g = C.lock().unwrap();
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(d) = map.get(&def) {
        return d;
    }
    let mut d = tables().defs[def].clone();
    match d.special {
        Special::Wolf => {
            d.health = 40.0;
            d.init_health = 40.0;
            d.attack = 4.0;
        }
        Special::Cat | Special::Ocelot => {
            d.health = 20.0;
            d.init_health = 20.0;
        }
        _ => {}
    }
    let d: &'static MobDef = Box::leak(Box::new(d));
    map.insert(def, d);
    d
}

fn apply_tamed(m: &mut Mob) {
    if m.tamed && matches!(m.def().special, Special::Wolf | Special::Cat | Special::Ocelot) {
        m.stats = tamed_def(m.def);
    }
}

/// 飼い主の鍵（保存の OwnerNew）: XUID。無ければ名前から（runtime id と重ならないよう上の桁を立てる）
pub fn owner_key(s: &Session) -> i64 {
    // BDS から取り込んだ人は BDS の UniqueID（BDS の飼っている動物の OwnerNew と同じ。12/8 前は XUID だったので、取り込んだ動物が誰の物でもなくなっていた）
    if let Some(u) = s.bds_uid {
        return u;
    }
    owner_key_of(&s.identity.xuid, &s.identity.display_name)
}

/// XUID か名前からの鍵（karo-world export が players/ のファイル名から同じ数を作る）
pub fn owner_key_of(xuid: &str, name: &str) -> i64 {
    if let Ok(x) = xuid.parse::<i64>() {
        if x > 0 {
            return x;
        }
    }
    let mut h: u64 = 0xcbf29ce484222325;
    for b in name.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    ((h >> 3) | (1 << 61)) as i64
}

/// property（番号 0 = sound_variant。critters.rs のもの）
pub fn props(m: &Mob) -> Vec<(u32, i32)> {
    match m.def().special {
        Special::Wolf | Special::Cat => vec![(0, m.ai.x.prop)],
        Special::Ocelot | Special::Parrot => vec![],
        _ => super::critters::props(m),
    }
}

/// 出てきたとき（newmob::init から）
pub fn init(m: &mut Mob, shared: &Shared, event: Option<&str>, rng: &mut Rng) {
    let sp = m.def().special;
    if !tame_sp(sp) {
        super::critters::init(m, shared, event, rng);
        return;
    }
    let ev = event.unwrap_or("").trim_start_matches("minecraft:");
    // 子供（entity_spawned の randomize: オオカミ 1/10・ネコ/ヤマネコ 1/4。出来事で決まっていればそれ）
    let baby_chance = match sp {
        Special::Wolf => 0.1,
        Special::Cat | Special::Ocelot => 0.25,
        _ => 0.0,
    };
    let baby = match ev {
        "spawn_wild_baby" | "spawn_tame_baby" | "entity_born" => true,
        "entity_spawned" => rng.f32() < baby_chance,
        _ => false,
    };
    if baby {
        if let Some(b) = m.def().baby.as_ref() {
            m.baby_ticks = b.duration * 20;
        }
    }
    match sp {
        Special::Wolf => {
            m.variant = wolf_variant(shared, m.pos);
            m.ai.x.prop = rng.range(0, 6); // randomize_sound_variant（7 つ同じ重み）
        }
        Special::Cat => {
            m.variant = if ev == "spawn_midnight_cat" { 9 } else { rng.range(0, 10) };
            m.ai.x.prop = rng.range(0, 1);
        }
        Special::Parrot => m.variant = rng.range(0, 4),
        _ => {}
    }
    if ev == "spawn_tame_adult" || ev == "spawn_tame_baby" {
        m.tamed = true;
        on_tamed(m);
    }
    m.ai.x.t1 = 100; // オウムが肩に乗るまでの待ち（find_mount の start_delay 5 秒）
    caps(m);
    // ヤマネコ: 大人が湧いたとき 1/7 で子を 2 匹（wild_child_ocelot_spawn）
    if sp == Special::Ocelot && ev == "entity_spawned" && !baby && rng.range(0, 6) == 0 {
        if let Ok(mut v) = BORN.lock() {
            v.push((m.pos, m.dim));
        }
    }
}

/// 湧いたときに子を 2 匹足すヤマネコ（位置・次元）。tick で出す
static BORN: Mutex<Vec<([f32; 3], i32)>> = Mutex::new(Vec::new());

/// 動き方の印（BDS の AddActor と同じ: 歩く 22・登る 19、飛ぶ 21）
fn caps(m: &mut Mob) {
    match m.def().special {
        Special::Parrot => set_flag(m, 21, true),
        Special::Wolf | Special::Cat | Special::Ocelot => {
            set_flag(m, 19, true);
            set_flag(m, 22, true);
        }
        _ => {}
    }
}

/// metadata の足し（肩のオウムの席 56 SeatOffset・57 SeatLockPassengerRotation）。数と書く所
pub fn meta_count(m: &Mob) -> u32 {
    (m.ai.x.st == ST_SHOULDER && m.def().special == Special::Parrot) as u32 * 2 + super::critters::meta_count(m)
}

pub fn write_meta(m: &Mob, w: &mut Writer) {
    super::critters::write_meta(m, w);
    if meta_count(m) == super::critters::meta_count(m) {
        return;
    }
    let side = if m.ai.x.cd2 == 0 { 0.4 } else { -0.4 };
    w.varu32(56).varu32(8).u8(8);
    w.f32(side).f32(-0.2).f32(-0.1);
    w.varu32(57).varu32(0).u8(0);
    w.u8(1);
}

/// オオカミの種類（wolf.json の minecraft:entity_spawned: 後に当たったものが勝つ）
fn wolf_variant(shared: &Shared, p: [f32; 3]) -> i32 {
    let Some(tags) = spawn::biome_tags_at(shared, [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]) else { return 0 };
    let has = |t: &str| tags.iter().any(|x| x == t);
    let mut v = 0; // 淡色（pale）
    if has("taiga") && !has("cold") && !has("mega") && !has("mutated") {
        v = 0;
    }
    if has("taiga") && has("cold") {
        v = 1; // ashen
    }
    if has("mega") && has("taiga") && has("forest") && !has("mutated") {
        v = 2; // black
    }
    if has("mega") && has("taiga") && has("forest") && has("mutated") {
        v = 3; // chestnut
    }
    if has("jungle") {
        v = 4; // rusty
    }
    if has("grove") {
        v = 5; // snowy
    }
    if has("savanna") {
        v = 6; // spotted
    }
    if has("mesa") {
        v = 7; // striped
    }
    if has("forest") && !has("birch") && !has("taiga") && !has("roofed") && !has("mutated") && !has("mountain") && !has("dappled_forest") {
        v = 8; // woods
    }
    v
}

/// なついた（on_tame）: 首輪・体力
fn on_tamed(m: &mut Mob) {
    match m.def().special {
        Special::Wolf | Special::Cat => {
            m.color = 14; // on_tame_collar_color / cat_tame の color 14（赤）
            apply_tamed(m);
            m.health = m.max_hp();
        }
        Special::Ocelot => {}
        _ => {}
    }
    m.persistent = true;
    m.ai.target = None;
    m.ai.x.prey = None;
    m.ai.x.spot = None;
    m.ai.angry_until = 0;
    m.meta_dirty = true;
}

/// スクリプトの tame()（owner = 飼い主の鍵と runtime id）。オオカミ・ネコ・オウムなら、手で飼ったときと同じ形にして true
pub fn tamed_by_script(m: &mut Mob, owner: Option<(i64, u64)>) -> bool {
    if !matches!(m.def().special, Special::Wolf | Special::Cat | Special::Parrot) {
        return false;
    }
    if let Some((key, rid)) = owner {
        m.owner = Some(key);
        m.ai.x.owner_rid = rid;
    }
    on_tamed(m);
    true
}

/// 読み込み（mod.rs の load_chunk から）
pub fn load(m: &mut Mob, c: &Compound) {
    if m.def().special == Special::None {
        return;
    }
    m.ai.x.sit = c.int("Sitting") == Some(1);
    if let Some(p) = c.int("KaroProp") {
        m.ai.x.prop = p as i32;
    }
    if let Some(Value::List(_, l)) = c.get("KaroProps") {
        for (i, v) in l.iter().take(3).enumerate() {
            if let Value::Int(x) = v {
                m.ai.x.props2[i] = *x;
            }
        }
    }
    if m.def().special == Special::Ocelot {
        m.ai.x.flag = c.int("KaroTrust") == Some(1);
    }
    let h = m.health;
    apply_tamed(m);
    m.health = h.min(m.max_hp());
    super::critters::load(m, c);
    sync_flags(m);
}

/// 保存（mod.rs の save から。Sitting は BDS と同じ名前）
pub fn save(m: &Mob, c: &mut Compound) {
    if m.def().special == Special::None {
        return;
    }
    c.insert("Sitting", Value::Byte(m.ai.x.sit as i8));
    c.insert("KaroProp", Value::Int(m.ai.x.prop));
    c.insert("KaroProps", Value::List(3, m.ai.x.props2.iter().map(|&x| Value::Int(x)).collect()));
    if m.def().special == Special::Ocelot && m.ai.x.flag {
        c.insert("KaroTrust", Value::Byte(1));
    }
    super::critters::save(m, c);
}

/// 見た目の flags を状態に合わせる
fn sync_flags(m: &mut Mob) {
    let sit = m.ai.x.sit;
    set_flag(m, F_SITTING, sit);
    caps(m);
}

/// 殴られた（newmob::on_hurt から）。片付けたら true（ふつうの逃げる・仕返しをしない）
pub fn on_hurt(m: &mut Mob, by: Option<ConnId>) -> bool {
    let sp = m.def().special;
    if !tame_sp(sp) {
        return super::critters::on_hurt(m, by);
    }
    // 座っていたら立つ・肩から降りるのは tick が見る
    if m.ai.x.sit {
        m.ai.x.sit = false;
        set_flag(m, F_SITTING, false);
    }
    if sp == Special::Cat && m.ai.x.st != 0 {
        m.ai.x.st = 0;
        set_flag(m, F_SLEEPING, false);
    }
    if sp != Special::Wolf {
        return false;
    }
    let Some(p) = by else { return true };
    if m.is_baby() {
        return false; // 子は逃げる（wolf_baby の panic）
    }
    // 飼い主には仕返ししない
    if m.tamed && OWNER_OF.lock().map(|o| o.get(&p).copied()).ok().flatten().is_some_and(|k| Some(k) == m.owner) {
        return true;
    }
    if m.ai.target != Some(p) {
        // 飛ばされて着地してから 20（ふつうはそこで飛びかかり、さらに 11＋20。BDS 1.26.70.3 12/23: 殴られて 42 tick 後に初めて噛む）
        m.ai.attack_cd = m.ai.attack_cd.max(31);
        m.ai.x.leapt = false;
    }
    m.ai.target = Some(p);
    m.ai.x.prey = None;
    // broadcast_anger_when_dying: false（倒れる一撃では仲間に知らせない）
    if !m.tamed {
        m.ai.angry_until = m.age + 500; // minecraft:angry duration 25
        if let (true, Ok(mut v)) = (m.health > 0.0, ANGER.lock()) {
            if v.len() < 64 {
                v.push((m.rid, m.pos, m.dim, p));
            }
        }
    }
    true
}

/// 受けるダメージ（newmob::damage から）。None なら受けない
pub fn damage(m: &mut Mob, dmg: f32, cause: &str) -> Option<f32> {
    let sp = m.def().special;
    if !tame_sp(sp) {
        return super::critters::damage(m, dmg, cause);
    }
    match sp {
        Special::Cat | Special::Ocelot | Special::Parrot if cause == "fall" => None,
        Special::Wolf if m.decor.is_some() && !matches!(cause, "fall" | "magic" | "starve" | "drowning" | "void" | "suffocation" | "fire_tick" | "lava" | "freezing") => {
            // オオカミの鎧が傷を全部受ける（耐久を ceil(傷) 減らす。壊れたら外れる）
            let mut a = m.decor.take().unwrap();
            let mut d = crate::game::enchant::damage(&a) + dmg.ceil() as i32;
            if d >= 64 {
                m.ai.x.body_dirty = true;
                m.ai.x.t2 = 1; // 壊れた音
                return None;
            }
            d = d.max(0);
            crate::game::enchant::set_damage(&mut a, d);
            m.decor = Some(a);
            m.ai.x.body_dirty = true;
            None
        }
        _ => Some(dmg),
    }
}

// ---- 飼い主・群れのできごと（ほかの所から呼ばれ、tick でまとめて片付ける） ----

/// 飼い主が殴ったモブ（owner_hurt_target）
static HITS: Mutex<Vec<(ConnId, u64)>> = Mutex::new(Vec::new());
/// 飼い主を殴ったモブ（owner_hurt_by_target）
static HURTS: Mutex<Vec<(ConnId, u64)>> = Mutex::new(Vec::new());
/// 殴られた野生のオオカミ（broadcast_anger: 20 以内の野生のオオカミも同じ人を狙う）
static ANGER: Mutex<Vec<(u64, [f32; 3], i32, ConnId)>> = Mutex::new(Vec::new());
/// 接続 → 飼い主の鍵（tick で作り直す）
static OWNER_OF: Mutex<Option<HashMap<ConnId, i64>>> = Mutex::new(None);

trait OwnerMap {
    fn get(&self, k: &ConnId) -> Option<&i64>;
}
impl OwnerMap for Option<HashMap<ConnId, i64>> {
    fn get(&self, k: &ConnId) -> Option<&i64> {
        self.as_ref().and_then(|m| m.get(k))
    }
}

pub fn owner_attacked(attacker: ConnId, target: u64) {
    if let Ok(mut v) = HITS.lock() {
        if v.len() < 64 {
            v.push((attacker, target));
        }
    }
}

pub fn owner_hurt(victim: ConnId, by: u64) {
    if let Ok(mut v) = HURTS.lock() {
        if v.len() < 64 {
            v.push((victim, by));
        }
    }
}

/// モブに殴られた人への追加（洞窟グモの毒。critters.rs）
pub fn on_melee_hit(s: &mut Session, d: &MobDef, difficulty: i32) {
    super::critters::on_melee_hit(s, d, difficulty);
}

/// 飼っている親の子（life.rs の breed から）
pub fn born(m: &mut Mobs, child: u64, a: u64, b: u64) {
    let (ta, oa, ca) = match m.list.get(&a) {
        Some(x) => (x.tamed, x.owner, x.color),
        None => return,
    };
    let cb = m.list.get(&b).map(|x| x.color).unwrap_or(ca);
    let Some(c) = m.list.get_mut(&child) else { return };
    let sp = c.def().special;
    if !tame_sp(sp) {
        super::critters::born(m, child, a, b);
        return;
    }
    if ta && sp != Special::Parrot {
        c.tamed = true;
        c.owner = oa;
        on_tamed(c);
        // combine_parent_colors: 首輪は親のどちらか
        c.color = if c.rid % 2 == 0 { ca } else { cb };
        c.health = c.max_hp();
    }
    if sp == Special::Ocelot {
        c.ai.x.flag = true; // entity_born は ocelot_trusting
    }
}

/// 毎 tick（newmob::tick から）: できごとの片付け・肩のオウム・逃げさせる
pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    let now = m.tick;
    // 接続 → 鍵
    if now % 20 == 0 {
        let map: HashMap<ConnId, i64> = sessions.iter().filter(|(_, s)| s.state == State::InGame).map(|(&id, s)| (id, owner_key(s))).collect();
        if let Ok(mut g) = OWNER_OF.lock() {
            *g = Some(map);
        }
    }
    let hits = HITS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let hurts = HURTS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let anger = ANGER.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    // 独自モブ（行動パック）の owner_hurt_target・owner_hurt_by_target・defend_trusted_target（飼い主は runtime id。custom_ai/fight.rs）
    if !hits.is_empty() || !hurts.is_empty() {
        let ev: Vec<(i64, u64, bool)> = hits.iter().map(|x| (x, false)).chain(hurts.iter().map(|x| (x, true))).filter_map(|((c, t), hurt)| sessions.get(c).map(|s| (s.runtime_id as i64, *t, hurt))).collect();
        for (owner, target, hurt) in ev {
            let Some((tp, td)) = m.list.get(&target).filter(|t| t.dead.is_none() && t.owner != Some(owner)).map(|t| (t.pos, t.dim)) else { continue };
            for x in m.list.values_mut() {
                let trusts = x.def().bpx.as_deref().is_some_and(|b| b.flags & crate::game::bp::entity::flag::TRUST != 0) && x.bpx.as_ref().is_some_and(|s| s.trusted.contains(&owner));
                if ((x.tamed && x.owner == Some(owner)) || trusts) && x.dead.is_none() && x.dim == td && x.def().custom.is_some() && ai::dist2(x.pos, tp) < 32.0 * 32.0 {
                    super::custom_ai::owner_event(x, target, tp, hurt);
                }
            }
        }
    }
    if !hits.is_empty() || !hurts.is_empty() {
        let keys: Vec<(i64, u64)> = hits.iter().chain(hurts.iter()).filter_map(|(c, t)| sessions.get(c).map(|s| (owner_key(s), *t))).collect();
        for (key, target) in keys {
            let Some(tp) = m.list.get(&target).filter(|t| t.dead.is_none()).map(|t| (t.pos, t.dim, t.tamed && t.owner == Some(key), t.def().id.clone())) else { continue };
            // 自分の飼っている動物・クリーパーは狙わない
            if tp.2 || tp.3 == "minecraft:creeper" || tp.3 == "minecraft:ghast" {
                continue;
            }
            for w in m.list.values_mut() {
                if w.def().special == Special::Wolf && w.tamed && w.owner == Some(key) && !w.ai.x.sit && w.dead.is_none() && w.dim == tp.1 && w.rid != target && ai::dist2(w.pos, tp.0) < 32.0 * 32.0 {
                    w.ai.x.prey = Some(target);
                    w.ai.x.spot = Some(tp.0);
                    w.ai.target = None;
                }
            }
        }
    }
    for (src, pos, dim, p) in anger {
        for w in m.list.values_mut() {
            // もう相手のいるオオカミは乗り換えない（BDS 1.26.70.3 12/23: 別々の人・牛に殴られた 3 頭は、それぞれ自分の相手を噛み続けた。
            // 前は互いの相手が入れ替わり、1 回噛んだだけでやめた）
            if w.rid != src && w.ai.target.is_none() && w.def().special == Special::Wolf && !w.tamed && w.dead.is_none() && w.dim == dim && ai::dist2(w.pos, pos) <= 20.0 * 20.0 && !w.is_baby() {
                w.ai.target = Some(p);
                w.ai.angry_until = w.age + 500;
            }
        }
    }
    let born = BORN.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    for (pos, dim) in born {
        let _g = crate::game::dim::enter(dim);
        if let Some(def) = tables().find("minecraft:ocelot") {
            for _ in 0..2 {
                let r = m.spawn_ex(shared, def, pos, 0.0, false, Some("minecraft:entity_born"));
                if let Some(c) = m.list.get_mut(&r) {
                    c.ai.x.flag = false; // entity_born_wild（野生の子）
                }
            }
        }
    }
    shoulder_tick(m, shared, sessions, out);
    super::critters::tick(m, shared, sessions, out);
    // クリーパー・ファントムをネコから逃がす（10 tick に 1 回。ネコ・ヤマネコのいる次元だけ）
    if now % 10 == 3 {
        let cats: Vec<([f32; 3], i32)> = m.list.values().filter(|x| x.dead.is_none() && matches!(x.def().special, Special::Cat | Special::Ocelot)).map(|x| (x.pos, x.dim)).collect();
        if !cats.is_empty() {
            for x in m.list.values_mut() {
                let (r, sp) = match x.def().id.as_str() {
                    "minecraft:creeper" => (6.0, 1.2),
                    "minecraft:phantom" => (16.0, 1.0),
                    _ => continue,
                };
                if x.dead.is_some() {
                    continue;
                }
                if let Some(c) = cats.iter().filter(|c| c.1 == x.dim && ai::dist2(c.0, x.pos) < r * r).min_by(|a, b| ai::dist2(a.0, x.pos).total_cmp(&ai::dist2(b.0, x.pos))) {
                    x.ai.x.flee_from = Some(c.0);
                    x.ai.x.flee_until = x.age + 20;
                    x.ai.x.flee_speed = sp;
                }
            }
        }
    }
}

/// 種類ごとの、ほかのモブ・人を見る所（newmob::mobs_tick から毎 tick）
#[allow(clippy::too_many_arguments)]
pub fn tick_one(m: &mut Mobs, rid: u64, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, sky: i32) {
    let Some(mb) = m.list.get(&rid) else { return };
    let sp = mb.def().special;
    if !tame_sp(sp) {
        super::critters::tick_one(m, rid, shared, ents, sessions, out, rng, sky);
        return;
    }
    let now = m.tick;
    let mb = m.list.get_mut(&rid).unwrap();
    // 飼い主の今の runtime id（1 秒に 1 回）
    if (now + rid) % 20 == 0 {
        let rid_now = mb.owner.filter(|_| mb.tamed).and_then(|k| sessions.values().find(|s| s.state == State::InGame && owner_key(s) == k)).map(|s| s.runtime_id).unwrap_or(0);
        if rid_now != mb.ai.x.owner_rid {
            mb.ai.x.owner_rid = rid_now;
            mb.meta_dirty = true;
        }
    }
    // 体力（オオカミの尻尾の高さ。BDS は飼う動物の体力が変わると UpdateAttributes を送る）
    if mb.ai.x.st != ST_SHOULDER && (mb.health - mb.ai.x.hp_sent).abs() > 0.01 {
        mb.ai.x.hp_sent = mb.health;
        let p = pk::update_attributes(rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max: mb.max_hp(), value: mb.health.max(0.0), default: mb.max_hp() }], 0);
        send_to(out, &mb.viewers, &p);
    }
    // 鎧が変わった
    if mb.ai.x.body_dirty {
        mb.ai.x.body_dirty = false;
        ride::refresh_body(mb, &shared.tables);
        send_to(out, &mb.viewers, &ride::body_packet(mb, &shared.tables));
        if mb.ai.x.t2 == 1 {
            mb.ai.x.t2 = 0;
            send_to(out, &mb.viewers, &mob_sound("armor.break_wolf", mb.center(), "minecraft:wolf"));
        }
    }
    // 怒った赤い目（野生のオオカミが狙っている間）
    if sp == Special::Wolf {
        let angry = !mb.tamed && (mb.ai.angry_until > mb.age || mb.ai.x.prey.is_some() || mb.ai.target.is_some());
        set_flag(mb, F_ANGRY, angry);
    }
    if (now + rid) % 5 != 0 {
        return;
    }
    match sp {
        Special::Wolf | Special::Cat | Special::Ocelot => hunt(m, rid),
        _ => {}
    }
    if sp == Special::Wolf && (now + rid) % 20 == 0 {
        llama_fear(m, shared, rid, rng);
    }
    if sp == Special::Cat {
        cat_bed(m, rid, shared, sessions, rng);
    }
    if sp == Special::Parrot && (now + rid) % 20 == 0 {
        parrot_dance(m, rid, shared);
    }
    // 鳴きまね（imitate.*）は送らない: BDS 12/8 に敵 4 体のそばで 60 秒見ても、オウムの声（ambient・imitate）は 1 つも届かなかった（クライアントが鳴らす）
}

/// 狩り・狙っているモブの位置（5 tick ごと）
fn hunt(m: &mut Mobs, rid: u64) {
    let mb = &m.list[&rid];
    let (pos, dim, sp, tamed, sit) = (mb.pos, mb.dim, mb.def().special, mb.tamed, mb.ai.x.sit);
    // 今の獲物
    if let Some(p) = mb.ai.x.prey {
        let alive = m.list.get(&p).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && ai::dist2(t.pos, pos) < 24.0 * 24.0).map(|t| t.pos);
        let mb = m.list.get_mut(&rid).unwrap();
        match alive {
            Some(tp) if !sit => mb.ai.x.spot = Some(tp),
            _ => {
                mb.ai.x.prey = None;
                mb.ai.x.spot = None;
                mb.ai.goal = None;
            }
        }
        return;
    }
    if sit || mb.is_baby() || mb.ai.target.is_some() || mb.leash.is_some() || (sp != Special::Wolf && tamed) {
        return;
    }
    // 探す（nearest_attackable_target）
    let (range, kinds): (f32, &[&str]) = match (sp, tamed) {
        (Special::Wolf, false) => (16.0, &["sheep", "rabbit", "fox", "skeleton", "baby_turtle"]),
        (Special::Wolf, true) => (16.0, &["skeleton"]),
        (Special::Cat, false) => (8.0, &["rabbit", "baby_turtle"]),
        (Special::Ocelot, _) => (8.0, &["chicken", "baby_turtle"]),
        _ => return,
    };
    let found = m
        .list
        .values()
        .filter(|t| t.rid != rid && t.dim == dim && t.dead.is_none() && ai::dist2(t.pos, pos) < range * range && (t.pos[1] - pos[1]).abs() < 8.0)
        .filter(|t| {
            let d = t.def();
            d.families.iter().any(|f| kinds.contains(&f.as_str()) || (f == "skeleton" && kinds.contains(&"skeleton"))) || (kinds.contains(&"baby_turtle") && d.id == "minecraft:turtle" && t.is_baby())
        })
        .min_by(|a, b| ai::dist2(a.pos, pos).total_cmp(&ai::dist2(b.pos, pos)))
        .map(|t| (t.rid, t.pos));
    if let Some((t, tp)) = found {
        let mb = m.list.get_mut(&rid).unwrap();
        mb.ai.x.prey = Some(t);
        mb.ai.x.spot = Some(tp);
        if sp == Special::Wolf && !tamed {
            mb.ai.angry_until = mb.age + 500;
        }
        if dbg() {
            eprintln!("飼う動物: {} {rid} が {t} を狙う", mb.def().id);
        }
    }
}

/// 野生のオオカミは 24 以内のラマを怖がる（強さ × 0.14。強さはわからないので 3 として 42%）
fn llama_fear(m: &mut Mobs, shared: &Shared, rid: u64, rng: &mut Rng) {
    let mb = &m.list[&rid];
    if mb.tamed || mb.ai.x.flee_until > mb.age || mb.age < mb.ai.x.t2 {
        return;
    }
    let (pos, dim, eye) = (mb.pos, mb.dim, mb.eye());
    let llama = m.list.values().find(|t| t.dim == dim && t.dead.is_none() && ai::is_llama(&t.def().id) && ai::dist2(t.pos, pos) < 24.0 * 24.0).map(|t| (t.pos, t.eye()));
    // 見えているラマだけ（BDS 1.26.70.3 12/23: 壁の向こうにラマがいても、殴ってきた牛を噛み続けた）
    let llama = llama.filter(|l| super::more::clear_line(m.terrain_in(dim), shared, eye, l.1)).map(|l| l.0);
    let mb = m.list.get_mut(&rid).unwrap();
    if let Some(lp) = llama {
        mb.ai.x.t2 = mb.age + 200;
        if rng.f32() < 0.42 {
            mb.ai.x.flee_from = Some(lp);
            mb.ai.x.flee_until = mb.age + 100;
            mb.ai.x.flee_speed = 1.5;
            mb.ai.x.prey = None;
            mb.ai.x.spot = None;
        }
    }
}

/// ネコ: 飼い主と寝る・朝の贈り物（5 tick ごと）
fn cat_bed(m: &mut Mobs, rid: u64, shared: &Shared, sessions: &HashMap<ConnId, Session>, rng: &mut Rng) {
    let mb = &m.list[&rid];
    if !mb.tamed || mb.ai.x.sit || mb.is_baby() {
        return;
    }
    let (pos, dim, st) = (mb.pos, mb.dim, mb.ai.x.st);
    let owner = mb.owner.and_then(|k| sessions.values().find(|s| s.state == State::InGame && owner_key(s) == k && s.dim == dim));
    let bed = owner.and_then(|s| s.body.sleeping);
    let mb = m.list.get_mut(&rid).unwrap();
    match (st, bed) {
        (0, Some(b)) => {
            let c = [b[0] as f32 + 0.5, b[1] as f32 + 0.6, b[2] as f32 + 0.5];
            // pet_sleep_with_owner: 10 の高さまで・飼い主の寝床へ
            if ai::dist2(c, pos) < 16.0 * 16.0 && (c[1] - pos[1]).abs() <= 10.0 {
                mb.ai.x.st = ST_TO_BED;
                mb.ai.x.spot = Some(c);
            }
        }
        (ST_TO_BED, Some(_)) => {
            if let Some(s) = mb.ai.x.spot {
                if ai::dist2(s, pos) < 1.2 * 1.2 {
                    mb.ai.x.st = ST_IN_BED;
                    mb.pos = s;
                    mb.ai.goal = None;
                    mb.ai.path.clear();
                    set_flag(mb, F_SLEEPING, true);
                }
            }
        }
        (ST_TO_BED | ST_IN_BED, None) => {
            let slept = st == ST_IN_BED;
            mb.ai.x.st = 0;
            mb.ai.x.spot = None;
            mb.ai.goal = None;
            set_flag(mb, F_SLEEPING, false);
            // 朝に起きた: cat_gift_for_owner（drop_item_chance 0.7。time_of_day 0.75〜0.8 = 日の出のころ）
            let t = shared.time.load(std::sync::atomic::Ordering::Relaxed).rem_euclid(24000);
            if slept && (t >= 23000 || t <= 1200) && rng.f32() < 0.7 {
                if let Some(s) = owner {
                    let at = [s.position[0], s.position[1] - 1.0, s.position[2]];
                    let ctx = defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck: 0 };
                    for st in tables().roll("loot_tables/entities/cat_gift.json", &ctx, &shared.tables, rng) {
                        super::newmob::pending_items().push((dim, st, at));
                    }
                    if dbg() {
                        eprintln!("ネコ {rid}: 朝の贈り物");
                    }
                }
            }
        }
        _ => {}
    }
}

/// ジュークボックスが鳴っている 3.5 以内で踊る
fn parrot_dance(m: &mut Mobs, rid: u64, shared: &Shared) {
    let mb = &m.list[&rid];
    let (pos, dim) = (mb.pos, mb.dim);
    let on_shoulder = mb.ai.x.st == ST_SHOULDER;
    let near = !on_shoulder
        && m.newworld.spots.at.iter().any(|((d, p), k)| {
            *d == dim && *k == spots::Kind::Jukebox && ai::dist2([p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5], pos) < 3.46 * 3.46 && {
                let _g = crate::game::dim::enter(dim);
                shared.world().and_then(|w| w.block_entity(*p, &shared.blocks, shared.fallback_block)).is_some_and(|be| be.compound("RecordItem").and_then(|i| i.str("Name")).is_some_and(|n| !n.is_empty()))
            }
        });
    let mb = m.list.get_mut(&rid).unwrap();
    set_flag(mb, F_DANCING, near);
}

/// 肩のオウム（毎 tick）: 乗る・人に合わせる・降りる
fn shoulder_tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    let _ = shared;
    let parrots: Vec<u64> = m.list.values().filter(|x| x.def().special == Special::Parrot && x.dead.is_none()).map(|x| x.rid).collect();
    for rid in parrots {
        let x = m.list.get(&rid).unwrap();
        if x.ai.x.st == ST_SHOULDER {
            let who = x.ai.x.owner;
            let seat = x.ai.x.cd2 as usize;
            let s = who.and_then(|c| sessions.get(&c)).filter(|s| s.state == State::InGame && !s.dead && s.dim == x.dim);
            let drop = match s {
                None => true,
                Some(s) => s.fall_distance() > 0.5 || s.body.swimming || s.body.flying || s.body.gliding || s.body.sleeping.is_some() || s.health < x.ai.x.hp_sent - 0.01,
            };
            let (spos, syaw, srid, shp) = s.map(|s| (s.position, s.yaw, s.runtime_id, s.health)).unwrap_or(([0.0; 3], 0.0, 0, 0.0));
            let x = m.list.get_mut(&rid).unwrap();
            if drop {
                off_shoulder(x, srid, out);
                continue;
            }
            x.ai.x.hp_sent = shp;
            // 席（player.json: 右 0.4・左 −0.4、下 0.2・後ろ 0.1。目の高さから）
            let side = if seat == 0 { 0.4 } else { -0.4 };
            let yr = syaw.to_radians();
            let (c, sn) = (yr.cos(), yr.sin());
            x.pos = [spos[0] + side * c + 0.1 * sn, spos[1] - 0.2 - 0.3, spos[2] + side * sn - 0.1 * c];
            x.sent_pos = x.pos;
            x.vel = [0.0; 3];
            x.yaw = syaw;
            x.head_yaw = syaw;
            x.on_ground = true;
            x.ai.goal = None;
            x.ai.path.clear();
            // 新しく見えた人にもつながりを送る
            let new: Vec<ConnId> = x.viewers.iter().copied().filter(|c| !x.mount_sent.contains(c)).collect();
            for c in new {
                out.push(c, pk::set_actor_link(srid as i64, rid as i64, 2, true, false));
                x.mount_sent.insert(c);
            }
            x.mount_sent.retain(|c| x.viewers.contains(c));
            continue;
        }
        // 乗る（find_mount: 飼っている・座っていない・待ちが終わった・2 以内の人。肩の空き）
        if !x.tamed || x.ai.x.sit || x.age < x.ai.x.t1 || x.leash.is_some() || x.is_baby() {
            continue;
        }
        let (pos, dim) = (x.pos, x.dim);
        let taken: Vec<(ConnId, u64)> = m.list.values().filter(|o| o.def().special == Special::Parrot && o.ai.x.st == ST_SHOULDER).filter_map(|o| o.ai.x.owner.map(|c| (c, o.ai.x.cd2))).collect();
        let cand = sessions.iter().filter(|(_, s)| s.state == State::InGame && !s.dead && s.dim == dim && s.game_mode != 6 && !s.body.flying && !s.body.swimming && s.body.sleeping.is_none() && s.fall_distance() <= 0.0).find_map(|(&id, s)| {
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            if ai::dist2(feet, pos) > 2.0 * 2.0 + 1.0 {
                return None;
            }
            let used: Vec<u64> = taken.iter().filter(|t| t.0 == id).map(|t| t.1).collect();
            (0..2u64).find(|i| !used.contains(i)).map(|seat| (id, seat, s.runtime_id, s.health))
        });
        let Some((who, seat, srid, hp)) = cand else { continue };
        let x = m.list.get_mut(&rid).unwrap();
        x.ai.x.st = ST_SHOULDER;
        x.ai.x.owner = Some(who);
        x.ai.x.cd2 = seat;
        x.ai.x.hp_sent = hp;
        x.meta_dirty = true;
        set_flag(x, F_DANCING, false);
        x.mount_sent.clear();
        for &c in &x.viewers {
            out.push(c, pk::set_actor_link(srid as i64, rid as i64, 2, true, false));
            x.mount_sent.insert(c);
        }
        if dbg() {
            eprintln!("オウム {rid}: 肩に乗った（席 {seat}）");
        }
    }
}

fn off_shoulder(x: &mut Mob, srid: u64, out: &mut Outbox) {
    for &c in &x.mount_sent {
        out.push(c, pk::set_actor_link(srid as i64, x.rid as i64, 0, true, false));
    }
    x.mount_sent.clear();
    x.ai.x.st = 0;
    x.ai.x.owner = None;
    x.ai.x.t1 = x.age + 100;
    x.meta_dirty = true;
    x.on_ground = false;
    send_to(out, &x.viewers, &x.move_packet(true));
    if dbg() {
        eprintln!("オウム {}: 肩から降りた", x.rid);
    }
}

/// 考え（newmob::think から）。振る舞いを持っていれば true
pub fn think(m: &mut Mob, c: &mut Ctx) -> bool {
    let sp = m.def().special;
    if !tame_sp(sp) {
        return super::critters::think(m, c);
    }
    let age = m.age;
    let d = m.def();
    // 肩の上・寝床の上
    if m.ai.x.st == ST_SHOULDER || (sp == Special::Cat && m.ai.x.st == ST_IN_BED) {
        m.ai.goal = None;
        m.ai.path.clear();
        return true;
    }
    // 水から出たら体を振る（オオカミ）
    if sp == Special::Wolf {
        let wet = physics::in_water(c.t, c.sh, m.pos, d.height);
        if m.ai.x.wet && !wet {
            m.ai.x.t2 = age + 40;
            set_flag(m, F_SHAKING, true);
        } else if m.ai.x.t2 > 0 && m.ai.x.t2 <= age && m.ai.x.t2 < age + 100 {
            set_flag(m, F_SHAKING, false);
        }
        m.ai.x.wet = wet;
    }
    // 座っている
    if m.ai.x.sit {
        m.ai.goal = None;
        m.ai.path.clear();
        m.ai.target = None;
        if m.on_ground || d.flies {
            ai::look_near(m, c);
        }
        return true;
    }
    // 逃げる（殴られた・火）
    if m.ai.panic_until > age {
        if m.ai.goal.is_none() {
            if let Some(pt) = ai::random_spot(m, c, 5, 4) {
                ai::stroll_to(m, c, pt, d.panic.max(1.25));
            }
        }
        return true;
    }
    let owner = if m.tamed && m.ai.x.owner_rid != 0 { c.players.iter().find(|p| p.rid == m.ai.x.owner_rid).cloned() } else { None };
    // 飼い主から離れすぎた: そばへ跳ぶ（follow_owner。12 より遠い。リード・乗っている時は跳ばない）
    if let Some(o) = &owner {
        if ai::dist2(o.feet, m.pos) > 12.0 * 12.0 && m.leash.is_none() && m.knot.is_none() && (m.age + m.rid) % 10 == 0 {
            if let Some(spot) = near_spot(m, c, o.feet) {
                c.actions.push(Action::New { mob: m.rid, act: Act::ToOwner(spot) });
                return true;
            }
        }
    }
    // 恋の相手・親・リード（life.rs が goal を決める）
    if m.ai.mate.is_some() || m.ai.follow.is_some() || m.leash.is_some() || m.knot.is_some() {
        return true;
    }
    // 人を狙っている（オオカミ）
    if sp == Special::Wolf {
        let tgt = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
        if m.ai.target.is_some() && tgt.is_none() {
            m.ai.target = None;
            m.ai.goal = None;
        }
        if let Some(p) = tgt {
            if !m.tamed && m.ai.angry_until <= age {
                m.ai.target = None;
            } else {
                leap(m, c, p.feet);
                ai::chase_and_hit(m, c, &p);
                return true;
            }
        }
    }
    // モブを狙っている（獲物の位置は tick_one が 5 tick ごとに入れる）
    if let (Some(prey), Some(s)) = (m.ai.x.prey, m.ai.x.spot) {
        let h = ((s[0] - m.pos[0]).powi(2) + (s[2] - m.pos[2]).powi(2)).sqrt();
        m.ai.look_at = Some([s[0], s[1] + 0.5, s[2]]);
        let speed = match sp {
            // ocelotattack: 忍び寄る 0.6・4 より近いと走る 1.33
            Special::Cat | Special::Ocelot => {
                if h > 4.0 {
                    0.6
                } else {
                    1.33
                }
            }
            _ => 1.0,
        };
        leap(m, c, s);
        let reach = d.width + 0.6;
        if h <= reach && (s[1] - m.pos[1]).abs() < 1.5 {
            m.ai.goal = None;
            m.ai.path.clear();
            if m.ai.attack_cd == 0 {
                m.ai.attack_cd = 20;
                m.ai.x.leapt = false;
                c.actions.push(Action::New { mob: m.rid, act: Act::MobHit(prey, d.attack) });
            }
        } else {
            ai::go_to(m, c, s, speed);
        }
        return true;
    }
    // 寝床へ（ネコ）
    if sp == Special::Cat && m.ai.x.st == ST_TO_BED {
        if let Some(s) = m.ai.x.spot {
            ai::go_to(m, c, s, 1.2);
            return true;
        }
    }
    // 飼い主に付いて行く（オオカミ・ネコ 10 → 2、オウム 5 → 1）
    if let Some(o) = &owner {
        let (start, stop) = if sp == Special::Parrot { (5.0, 1.0) } else { (10.0, 2.0) };
        let d2 = ai::dist2(o.feet, m.pos);
        if d2 > start * start || (m.ai.goal.is_some() && m.ai.x.t1 == 1 && d2 > stop * stop) {
            m.ai.x.t1 = 1;
            m.ai.look_at = Some(o.eye);
            ai::go_to(m, c, o.feet, 1.0);
            return true;
        }
        if m.ai.x.t1 == 1 {
            m.ai.x.t1 = age + 100; // 着いた（オウムが肩に乗るまでの待ちも兼ねる）
            m.ai.goal = None;
            m.ai.path.clear();
        }
    }
    // 骨・肉を持った人を首をかしげて見る（オオカミの beg: 8 以内・1〜2 秒）
    if sp == Special::Wolf {
        let beg = c.players.iter().find(|p| ai::dist2(p.eye, m.eye()) < 64.0 && BEG.contains(&p.held.trim_start_matches("minecraft:"))).map(|p| p.eye);
        set_flag(m, F_INTERESTED, beg.is_some());
        if let Some(e) = beg {
            m.ai.look_at = Some(e);
            m.ai.goal = None;
            return true;
        }
    }
    // 野生のネコ・信頼していないヤマネコ: 魚を持っていれば寄る、持っていない人からは逃げる（10）
    if matches!(sp, Special::Cat | Special::Ocelot) && !m.tamed && !(sp == Special::Ocelot && m.ai.x.flag) {
        if ai::tempt(m, c) {
            return true;
        }
        let near = c.players.iter().filter(|p| p.targetable || p.dim == m.dim).map(|p| (p.feet, ai::dist2(p.feet, m.pos))).filter(|x| x.1 < 100.0).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((f, d2)) = near {
            m.ai.x.flee_from = Some(f);
            m.ai.x.flee_until = age + 20;
            m.ai.x.flee_speed = if d2 < 49.0 { 1.33 } else { 0.8 };
            return true;
        }
    } else if ai::tempt(m, c) {
        return true;
    }
    // ふだん
    if d.flies {
        if m.ai.goal.is_none() && c.rng.next() % 60 == 0 {
            if let Some(pt) = ai::random_spot(m, c, 15, 1) {
                ai::go_to(m, c, pt, 1.0);
            }
        }
        ai::look_near(m, c);
        return true;
    }
    ai::look_near(m, c);
    ai::wander(m, c, d.stroll.max(0.8));
    true
}

/// beg の物（wolf.json）
const BEG: [&str; 12] = ["bone", "porkchop", "cooked_porkchop", "chicken", "cooked_chicken", "beef", "cooked_beef", "rotten_flesh", "mutton", "cooked_mutton", "rabbit", "cooked_rabbit"];

/// 飛びかかる（leap_at_target: 2〜4 の間・地面・1/5。横は向きへ 0.4、縦 0.4）
fn leap(m: &mut Mob, c: &mut Ctx, to: [f32; 3]) {
    if !m.on_ground || m.is_baby() {
        return;
    }
    let (dx, dz) = (to[0] - m.pos[0], to[2] - m.pos[2]);
    let h = (dx * dx + dz * dz).sqrt();
    // オオカミは 2〜4 離れるとすぐ飛びかかり、着地してから 20 tick で噛む（BDS 1.26.70.3 12/23: 噛む間隔は 20 か 31 = 飛ぶ 11＋20）。
    // 噛むまでに 1 回だけ（待ち終わっても届かなければもう 1 回）
    if m.def().special == Special::Wolf {
        if !(2.0..=4.0).contains(&h) || m.ai.x.leapt && m.ai.attack_cd > 0 {
            return;
        }
        m.ai.x.leapt = true;
        m.ai.attack_cd = 31;
        m.vel = [dx / h * 0.4 + m.vel[0] * 0.2, 0.4, dz / h * 0.4 + m.vel[2] * 0.2];
        m.on_ground = false;
        return;
    }
    if (2.0..=4.0).contains(&h) && c.rng.next() % 5 == 0 {
        m.vel = [dx / h * 0.4 + m.vel[0] * 0.2, 0.4, dz / h * 0.4 + m.vel[2] * 0.2];
        m.on_ground = false;
    }
}

/// 飼い主のそばの立てる所（Java の TeleportToOwner: ±3 の中で 2 より離れた所を 10 回）
fn near_spot(m: &Mob, c: &mut Ctx, feet: [f32; 3]) -> Option<[f32; 3]> {
    let tall = (m.def().height.ceil() as i32).clamp(1, 3);
    let (bx, by, bz) = (feet[0].floor() as i32, feet[1].floor() as i32, feet[2].floor() as i32);
    for _ in 0..10 {
        let (dx, dz) = (c.rng.range(-3, 3), c.rng.range(-3, 3));
        if dx.abs() < 2 && dz.abs() < 2 {
            continue;
        }
        for dy in [0, 1, -1] {
            let p = [bx + dx, by + dy, bz + dz];
            if m.def().flies {
                if c.t.boxes(c.sh, p).is_empty() {
                    return Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
                }
            } else if path::walkable(c.t, c.sh, p, tall, true) && !c.t.is_water(c.sh, p) {
                return Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
            }
        }
    }
    None
}

/// AI が決めた動き（newmob::act から）
#[allow(clippy::too_many_arguments)]
pub fn act(m: &mut Mobs, mob: u64, a: Act, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    let _ = (shared, sessions);
    match a {
        Act::MobHit(target, dmg) => {
            let Some(mb) = m.list.get(&mob) else { return };
            let (pos, viewers, id) = (mb.pos, mb.viewers.clone(), mb.def().id.clone());
            send_to(out, &viewers, &pk::actor_event(mob, 4, 0));
            let _ = pos;
            if m.list.get(&target).is_none_or(|t| t.dead.is_some()) {
                return;
            }
            let dealt = super::mobfight::strike(m, mob, target, dmg, "entity_attack", difficulty, out, rng);
            let Some(t) = m.list.get(&target) else { return };
            if dbg() {
                eprintln!("飼う動物: {id} {mob} が {} {target} を殴る {dmg:.1}（残り {:.1}）", t.def().id, t.health);
            }
            super::critters::after_hit(m, mob, target, dealt, out);
        }
        Act::ToOwner(p) => {
            let Some(mb) = m.list.get_mut(&mob) else { return };
            mb.pos = p;
            mb.vel = [0.0; 3];
            mb.ai.goal = None;
            mb.ai.path.clear();
            mb.fall = 0.0;
            mb.sent_pos = p;
            send_to(out, &mb.viewers, &mb.move_packet(true));
            if dbg() {
                eprintln!("飼う動物: {} {mob} が飼い主のそばへ跳んだ", mb.def().id);
            }
        }
        _ => {}
    }
}

/// 回復の量（healable）
fn heal_amount(sp: Special, item: &str) -> Option<f32> {
    let n = item.trim_start_matches("minecraft:");
    Some(match sp {
        Special::Wolf => match n {
            "porkchop" | "beef" | "rabbit" => 6.0,
            "cooked_porkchop" | "cooked_beef" => 16.0,
            "cod" | "salmon" | "chicken" | "mutton" => 4.0,
            "tropical_fish" | "pufferfish" => 2.0,
            "cooked_cod" | "cooked_rabbit" => 10.0,
            "cooked_salmon" | "cooked_chicken" | "cooked_mutton" => 12.0,
            "rotten_flesh" => 8.0,
            "rabbit_stew" => 20.0,
            _ => return None,
        },
        Special::Cat => match n {
            "cod" | "salmon" => 2.0,
            _ => return None,
        },
        _ => return None,
    })
}

fn tame_items(sp: Special) -> &'static [&'static str] {
    match sp {
        Special::Wolf => &["bone"],
        Special::Cat | Special::Ocelot => &["cod", "salmon"],
        Special::Parrot => &["wheat_seeds", "pumpkin_seeds", "melon_seeds", "beetroot_seeds", "pitcher_pod", "torchflower_seeds"],
        _ => &[],
    }
}

/// 持っている物を 1 つ減らす（クリエイティブは減らない）
pub(super) fn use_one(sessions: &mut HashMap<ConnId, Session>, id: ConnId) {
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.game_mode == 1 {
        return;
    }
    let slot = s.inv.held_slot as usize;
    if let Some(mut h) = s.inv.main[slot].clone() {
        h.count = h.count.saturating_sub(1);
        s.inv.set(crate::game::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
        s.resend_slot(slot);
    }
}

/// 触った（newmob::interact から）。片付けたら true（名札・リードは life.rs へ回す）
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(mb) = ents.mobs.list.get(&target) else { return false };
    let sp = mb.def().special;
    if !tame_sp(sp) {
        return super::critters::interact(ents, sessions, shared, id, target, out);
    }
    let Some(s) = sessions.get(&id) else { return false };
    let key = owner_key(s);
    let sneaking = s.body.sneaking;
    let held = s.inv.held().cloned();
    let item = held.as_ref().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    let short = item.trim_start_matches("minecraft:").to_string();
    if short == "name_tag" || short == "lead" || mb.dead.is_some() {
        return false;
    }
    let mut rng = Rng::new();
    let m = ents.mobs.list.get_mut(&target).unwrap();
    let is_owner = m.tamed && m.owner == Some(key);
    // クッキー（オウム）: 致死毒
    if sp == Special::Parrot && short == "cookie" && m.ai.x.st != ST_SHOULDER {
        m.add_effect(crate::game::effects::FATAL_POISON, 0, 1000, true, out);
        send_to(out, &m.viewers, &mob_sound("eat", m.eye(), &m.def().id));
        use_one(sessions, id);
        return true;
    }
    // なつかせる・信頼させる
    if !m.tamed && !(sp == Special::Ocelot && m.ai.x.flag) && tame_items(sp).contains(&short.as_str()) && !m.is_baby() {
        use_one(sessions, id);
        let m = ents.mobs.list.get_mut(&target).unwrap();
        if rng.f32() < 0.33 {
            if sp == Special::Ocelot {
                // 信頼（on_trust）。BDS は flags を変えない（12/7 BDS で確かめた）
                m.ai.x.flag = true;
                m.persistent = true;
            } else if crate::script::events::tamed_before(m, sessions.get(&id)) {
                m.tamed = true;
                m.owner = Some(key);
                m.ai.x.owner_rid = sessions.get(&id).map(|s| s.runtime_id).unwrap_or(0);
                on_tamed(m);
                crate::script::events::tamed(m, sessions.get(&id));
            }
            send_to(out, &m.viewers, &pk::actor_event(target, 7, 0)); // TamingSucceeded（ハート）
            if dbg() {
                eprintln!("飼う動物: {} {target} がなついた", m.def().id);
            }
        } else {
            send_to(out, &m.viewers, &pk::actor_event(target, 6, 0)); // TamingFailed（煙）
        }
        return true;
    }
    if !is_owner {
        return false;
    }
    // ここから飼い主
    let adult = !m.is_baby();
    if sp == Special::Wolf && !sneaking {
        // 鎧を付ける・ハサミで外す・甲羅で直す（wolf_armorable）
        if short == "wolf_armor" && adult && m.decor.is_none() {
            let mut one = held.clone().unwrap();
            one.count = 1;
            one.stack_id = 0;
            m.decor = Some(one);
            m.ai.x.body_dirty = true;
            send_to(out, &m.viewers, &mob_sound("armor.equip_wolf", m.center(), "minecraft:wolf"));
            use_one(sessions, id);
            return true;
        }
        if short == "shears" && m.decor.is_some() {
            let a = m.decor.take().unwrap();
            m.ai.x.body_dirty = true;
            let pos = m.center();
            send_to(out, &m.viewers, &mob_sound("armor.unequip_wolf", pos, "minecraft:wolf"));
            ents.spawn_item(shared, sessions, out, a, pos, [0.0, 0.2, 0.0], 10);
            return true;
        }
        if short == "armadillo_scute" && m.ai.x.sit && m.decor.as_ref().is_some_and(|a| crate::game::enchant::damage(a) > 0) {
            let mut a = m.decor.take().unwrap();
            let d = (crate::game::enchant::damage(&a) - 8).max(0);
            crate::game::enchant::set_damage(&mut a, d);
            m.decor = Some(a);
            m.ai.x.body_dirty = true;
            send_to(out, &m.viewers, &mob_sound("armor.repair_wolf", m.center(), "minecraft:wolf"));
            use_one(sessions, id);
            return true;
        }
    }
    // 回復（healable。満タンでなければ）
    if let Some(h) = heal_amount(sp, &item) {
        if m.health < m.max_hp() {
            m.health = (m.health + h).min(m.max_hp());
            send_to(out, &m.viewers, &pk::actor_event(target, 57, held.as_ref().map(|h| (h.id as i32) << 16 | h.meta as i32).unwrap_or(0)));
            use_one(sessions, id);
            return true;
        }
    }
    // 染める（首輪）
    if matches!(sp, Special::Wolf | Special::Cat) {
        if let Some(col) = life::dye_colour(&item, held.as_ref().map(|h| h.meta).unwrap_or(0)) {
            if m.color != col {
                m.color = col;
                m.meta_dirty = true;
                use_one(sessions, id);
                return true;
            }
            return false;
        }
    }
    // 繁殖の物は life.rs へ（満タンのときだけ: require_full_health）
    if m.def().breed.as_ref().is_some_and(|b| b.items.iter().any(|i| *i == item)) {
        return m.health < m.max_hp();
    }
    // 座る・立つ（sittable）
    if sneaking && !item.is_empty() {
        return false;
    }
    let sit = !m.ai.x.sit;
    m.ai.x.sit = sit;
    m.ai.target = None;
    m.ai.x.prey = None;
    m.ai.x.spot = None;
    m.ai.goal = None;
    m.ai.path.clear();
    if sp == Special::Cat && m.ai.x.st != 0 {
        m.ai.x.st = 0;
        set_flag(m, F_SLEEPING, false);
    }
    set_flag(m, F_SITTING, sit);
    if dbg() {
        eprintln!("飼う動物: {} {target} が{}", m.def().id, if sit { "座った" } else { "立った" });
    }
    true
}

/// /event entity の出来事（飼い主なしでなつく・信頼・怒る）。起こしたら true
pub fn on_event(m: &mut Mob, ev: &str) -> bool {
    let sp = m.def().special;
    if !tame_sp(sp) {
        return super::critters::on_event(m, ev);
    }
    match ev.trim_start_matches("minecraft:") {
        "on_tame" if sp != Special::Ocelot => {
            m.tamed = true;
            on_tamed(m);
            true
        }
        "on_trust" if sp == Special::Ocelot => {
            m.ai.x.flag = true;
            true
        }
        "become_angry" if sp == Special::Wolf => {
            m.ai.angry_until = m.age + 500;
            set_flag(m, F_ANGRY, true);
            true
        }
        _ => false,
    }
}
