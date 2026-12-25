//! 統合版の人へ送るパケットのうち、見た目・音・動きのもの（統合版のパケットの読み替え）を Java の人へ送る。
//!
//! mod.rs の tick で、Java の人に積まれた統合版のパケットを 1 つずつ `handle` に渡す。読み替えたら true（play::bedrock_message へは回さない）。
//! - SetActorMotion(40): 自分の速度（殴られる・爆発・矢・釣り竿・ウィンドチャージ）→ SET_ENTITY_MOTION
//! - LevelEvent(25): 粒（壊れる破片・煙・ポーション・爆発・骨粉…）→ LEVEL_EVENT / LEVEL_PARTICLES、音（発射装置・額縁・金床…）→ LEVEL_EVENT / SOUND、
//!   ひび（3600/3601）→ BLOCK_DESTRUCTION。天気（3001〜3004）は読まずに、ゲームの天気の状態から GAME_EVENT 1/2/7/8 を送る（tick）
//! - LevelSoundEvent(123): 名前（＋エンティティ／ブロック）→ 統合版の sounds.json で音の定義名 → Java の音（fx_sounds.tsv）→ SOUND
//! - PlaySound(86)・StopSound(87): 定義名 → Java の音。引けない名前（アドオンの独自の音）は名前のまま custom で送る
//! - SpawnParticleEffect(118): バニラの粒 → fx_particles.tsv の Java の粒。アドオンの独自の粒（RP の particles/*.json）は custom.rs
//! - Animate(44): クリティカル（4・5）→ ANIMATE 1・2。腕を振る（1）・起きる（3）・ActorEvent 4（攻撃）は ents.rs。ActorEvent(27): なつく・ハート・村人・花火… → ENTITY_EVENT
//! - BlockEvent(26): チェストのふた → BLOCK_EVENT。TakeItemActor(17) → TAKE_ITEM_ENTITY。PlayerStartItemCooldown(176) → COOLDOWN
//! - AddActor(13)/RemoveActor(14) の雷だけ → ADD_ENTITY lightning_bolt / REMOVE_ENTITIES（雷はエンティティの一覧に入っていない）
//! - Transfer(85) → TRANSFER（行き先の Java の口は KARO_JAVA_TRANSFER で決める）
//!
//! 状態（Fx）は 1 人に 1 つ（JavaServer.fx）。表は data/java/26.3 の particle_types.tsv・sound_events.tsv・fx_sounds.tsv・fx_particles.tsv
//! （tools/java-fx-data.py で作る）。

use super::codec::W;
use super::data::JavaData;
use super::net::WCmd;
use super::play::JP;
use crate::game::session::Shared;
use std::collections::HashMap;
use std::sync::OnceLock;

/// play の clientbound パケットを始める（番号は呼ぶ所ごとに 1 回だけ引く）
macro_rules! pk {
    ($d:expr, $n:literal) => {{
        static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
        W::packet(*P.get_or_init(|| $d.pid("play", "clientbound", $n)))
    }};
}

macro_rules! jfile {
    ($f:literal) => {
        include_bytes!(concat!("../../data/java/26.3/", $f))
    };
}

fn tsv(b: &'static [u8]) -> impl Iterator<Item = Vec<&'static str>> {
    std::str::from_utf8(b).unwrap_or("").lines().filter(|l| !l.is_empty()).map(|l| l.split('\t').collect())
}

/// 音 1 つ（Java の音・大きさ・高さ）
#[derive(Clone, Copy)]
struct Snd {
    id: u32,
    vol: f32,
    pitch: f32,
}

/// 統合版の粒 1 つ → Java の粒
#[derive(Clone)]
pub(crate) struct Part {
    pub ty: u32,
    pub name: &'static str,
    pub count: i32,
    pub spread: f32,
    pub speed: f32,
    pub extra: &'static str,
}

struct Tables {
    particle: HashMap<&'static str, u32>,
    sound: HashMap<&'static str, u32>,
    sound_names: Vec<&'static str>,
    /// i: 事象 → 音
    ind: HashMap<&'static str, Snd>,
    /// d: エンティティの既定
    def: HashMap<&'static str, Snd>,
    /// e: (エンティティ, 事象)
    ent: HashMap<(&'static str, &'static str), Snd>,
    /// b: (音の種類, 事象)
    blk: HashMap<(&'static str, &'static str), Snd>,
    /// t: ブロック → 音の種類
    btype: HashMap<&'static str, &'static str>,
    /// p: 定義名 → Java の音
    play: HashMap<&'static str, u32>,
    parts: HashMap<&'static str, Part>,
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = Tables { particle: HashMap::new(), sound: HashMap::new(), sound_names: vec![], ind: HashMap::new(), def: HashMap::new(), ent: HashMap::new(), blk: HashMap::new(), btype: HashMap::new(), play: HashMap::new(), parts: HashMap::new() };
        for f in tsv(jfile!("particle_types.tsv")) {
            if let (Some(i), Some(n)) = (f.first().and_then(|v| v.parse().ok()), f.get(1)) {
                t.particle.insert(*n, i);
            }
        }
        for f in tsv(jfile!("sound_events.tsv")) {
            if let (Some(i), Some(n)) = (f.first().and_then(|v| v.parse::<u32>().ok()), f.get(1)) {
                t.sound.insert(*n, i);
                if t.sound_names.len() <= i as usize {
                    t.sound_names.resize(i as usize + 1, "");
                }
                t.sound_names[i as usize] = n;
            }
        }
        let snd = |t: &Tables, n: &str, v: &str, p: &str| -> Option<Snd> { Some(Snd { id: *t.sound.get(n)?, vol: v.parse().unwrap_or(1.0), pitch: p.parse().unwrap_or(1.0) }) };
        for f in tsv(jfile!("fx_sounds.tsv")) {
            match (f[0], f.len()) {
                ("i", 5) => {
                    if let Some(s) = snd(&t, f[2], f[3], f[4]) {
                        t.ind.insert(f[1], s);
                    }
                }
                ("d", 5) => {
                    if let Some(s) = snd(&t, f[2], f[3], f[4]) {
                        t.def.insert(f[1], s);
                    }
                }
                ("e", 6) => {
                    if let Some(s) = snd(&t, f[3], f[4], f[5]) {
                        t.ent.insert((f[1], f[2]), s);
                    }
                }
                ("b", 6) => {
                    if let Some(s) = snd(&t, f[3], f[4], f[5]) {
                        t.blk.entry((f[1], f[2])).or_insert(s);
                    }
                }
                ("t", 3) => {
                    t.btype.insert(f[1], f[2]);
                }
                ("p", 3) => {
                    if let Some(&i) = t.sound.get(f[2]) {
                        t.play.insert(f[1], i);
                    }
                }
                _ => {}
            }
        }
        for f in tsv(jfile!("fx_particles.tsv")) {
            if f.len() < 5 {
                continue;
            }
            let Some(&ty) = t.particle.get(f[1]) else { continue };
            t.parts.insert(f[0], Part { ty, name: f[1], count: f[2].parse().unwrap_or(1), spread: f[3].parse().unwrap_or(0.0), speed: f[4].parse().unwrap_or(0.0), extra: f.get(5).copied().unwrap_or("") });
        }
        t
    })
}

pub(crate) fn particle_id(name: &str) -> Option<u32> {
    tables().particle.get(name).copied()
}

pub(crate) fn vanilla_part(name: &str) -> Option<&'static Part> {
    tables().parts.get(name)
}

/// 自分の操作（play.rs から記録する）。Java のクライアントは、自分で壊す粒・音・ひび、自分で置く音を自分で出す
/// （バニラのサーバーは本人を除いて送る: Level.levelEvent(player, 2001…)・destroyBlockProgress・playSound(player…)）。
/// 統合版向けには本人にも送るので、Java の人へは自分の分を落とす
#[derive(Default)]
pub(crate) struct Own {
    /// 掘っている位置（始めた〜やめた／壊した）
    digging: std::cell::Cell<Option<[i32; 3]>>,
    /// 壊した・置いた位置と時刻（少しのあいだ覚える）
    broke: Vec<([i32; 3], std::time::Instant)>,
    placed: Vec<([i32; 3], std::time::Instant)>,
}

impl Own {
    const KEEP: std::time::Duration = std::time::Duration::from_millis(1500);
    /// PLAYER_ACTION（0 始める・2 やめる・3 壊し終えた。クリエイティブは 0 で壊れる）
    pub(crate) fn action(&mut self, a: i32, pos: [i32; 3]) {
        match a {
            0 => {
                self.digging.set(Some(pos));
                self.mark_broke(pos);
            }
            2 => self.digging.set(None),
            3 => {
                self.digging.set(None);
                self.mark_broke(pos);
            }
            _ => {}
        }
    }
    /// USE_ITEM_ON（押した位置と面 → 置かれる位置。押したブロックが置き換わるもの（草など）もあるので両方）
    pub(crate) fn place(&mut self, pos: [i32; 3], face: u8) {
        let d = match face {
            0 => [0, -1, 0],
            1 => [0, 1, 0],
            2 => [0, 0, -1],
            3 => [0, 0, 1],
            4 => [-1, 0, 0],
            _ => [1, 0, 0],
        };
        let now = std::time::Instant::now();
        self.placed.retain(|e| now.duration_since(e.1) < Self::KEEP);
        self.placed.push(([pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]], now));
        self.placed.push((pos, now));
    }
    fn mark_broke(&mut self, pos: [i32; 3]) {
        let now = std::time::Instant::now();
        self.broke.retain(|e| now.duration_since(e.1) < Self::KEEP && e.0 != pos);
        self.broke.push((pos, now));
    }
    fn is_mine(list: &[([i32; 3], std::time::Instant)], p: [i32; 3]) -> bool {
        list.iter().any(|e| e.0 == p && e.1.elapsed() < Self::KEEP)
    }
    /// 壊れた（クリエイティブはやめる・終えるが来ない）
    pub(crate) fn done(&self, p: [i32; 3]) {
        if self.digging.get() == Some(p) {
            self.digging.set(None);
        }
    }
    /// 自分で壊した（掘っている）位置
    fn dug(&self, p: [i32; 3]) -> bool {
        self.digging.get() == Some(p) || Self::is_mine(&self.broke, p)
    }
    fn put(&self, p: [i32; 3]) -> bool {
        Self::is_mine(&self.placed, p)
    }
}

fn block_of(pos: [f32; 3]) -> [i32; 3] {
    [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32]
}

/// 1 人ぶんの状態
#[derive(Default)]
pub(crate) struct Fx {
    tick: u64,
    rng: u64,
    /// 出した雷（Java の番号・消す tick・出した tick）
    bolts: Vec<(u64, u64, u64)>,
    /// ひび（位置・始めた tick・壊れるまでの tick・送った段）
    cracks: Vec<([i32; 3], u64, f32, i8)>,
    /// 送った天気（雨・雷・次元）
    weather: Option<(bool, bool, i32)>,
    /// アドオンの独自の粒（display）
    pub(crate) disp: super::custom::Shown,
    /// スクリプトのカメラ（camera.rs）
    pub(crate) cam: super::camera::Cam,
}

impl Fx {
    pub(crate) fn rand(&mut self) -> u64 {
        if self.rng == 0 {
            let mut b = [0u8; 8];
            let _ = getrandom::fill(&mut b);
            self.rng = u64::from_le_bytes(b) | 1;
        }
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }
    /// 0..1
    pub(crate) fn f(&mut self) -> f32 {
        (self.rand() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub(crate) fn disp_id(&mut self) -> i32 {
        self.disp.new_id()
    }
    pub(crate) fn tick_now(&self) -> u64 {
        self.tick
    }
}

pub(crate) fn send(jp: &JP, w: W) {
    let _ = jp.tx.send(WCmd::Pkt(w.finish()));
}

/// Vec3 の低精度の形（26.3 の net.minecraft.network.LpVec3）。速度（ブロック/tick）
pub(crate) fn lp_vec3(w: &mut W, v: [f64; 3]) {
    let san = |d: f64| if d.is_nan() { 0.0 } else { d.clamp(-1.7179869183E10, 1.7179869183E10) };
    let (x, y, z) = (san(v[0]), san(v[1]), san(v[2]));
    let m = x.abs().max(y.abs()).max(z.abs());
    if m < 3.051944088384301E-5 {
        w.u8(0);
        return;
    }
    let scale = m.ceil() as i64;
    let big = (scale & 3) != scale;
    let markers = if big { (scale & 3) | 4 } else { scale };
    let pack = |d: f64| -> i64 { ((d * 0.5 + 0.5) * 32766.0).round() as i64 & 0x7fff };
    let buf: i64 = markers | (pack(x / scale as f64) << 3) | (pack(y / scale as f64) << 18) | (pack(z / scale as f64) << 33);
    w.u8(buf as u8).u8((buf >> 8) as u8);
    w.0.extend_from_slice(&((buf >> 16) as u32).to_be_bytes());
    if big {
        w.varint((scale >> 2) as i32);
    }
}

// ---- 音 ----

/// 音の種類（SoundSource）
mod cat {
    pub const MASTER: i32 = 0;
    pub const BLOCK: i32 = 4;
    pub const HOSTILE: i32 = 5;
    pub const NEUTRAL: i32 = 6;
    pub const PLAYER: i32 = 7;
}

/// SOUND（登録の音）。位置は 8 倍の整数
fn sound_id(fx: &mut Fx, jp: &JP, data: &JavaData, id: u32, category: i32, pos: [f32; 3], vol: f32, pitch: f32) {
    let mut w = pk!(data, "CLIENTBOUND_SOUND");
    w.varint(id as i32 + 1).varint(category);
    w.i32((pos[0] * 8.0) as i32).i32((pos[1] * 8.0) as i32).i32((pos[2] * 8.0) as i32);
    w.f32(vol).f32(pitch).i64(fx.rand() as i64);
    send(jp, w);
}

/// Java の名前に使えない字を外す（a-z0-9_.-/ と名前空間の :）
fn res_name(name: &str) -> String {
    let s: String = name.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || "_.-/:".contains(c) { c } else { '_' }).collect();
    if s.contains(':') { s } else { format!("minecraft:{s}") }
}

/// 統合版の待ち時間の分類 → Java の組（バニラの物は、物の名前がそのまま組になる。独自の物は rpack.rs が部品で付ける）
pub(crate) fn cooldown_group(cat: &str) -> String {
    if cat == "chorusfruit" { "minecraft:chorus_fruit".into() } else { res_name(cat) }
}

/// SOUND（登録に無い音: 名前のまま。Java のリソースパックが持っていれば鳴る）
fn sound_custom(fx: &mut Fx, jp: &JP, data: &JavaData, name: &str, category: i32, pos: [f32; 3], vol: f32, pitch: f32) {
    let mut w = pk!(data, "CLIENTBOUND_SOUND");
    w.varint(0).string(&res_name(name)).bool(false).varint(category);
    w.i32((pos[0] * 8.0) as i32).i32((pos[1] * 8.0) as i32).i32((pos[2] * 8.0) as i32);
    w.f32(vol).f32(pitch).i64(fx.rand() as i64);
    send(jp, w);
}

fn java_sound(name: &str) -> Option<u32> {
    tables().sound.get(name).copied()
}

/// 音符ブロックの楽器（統合版の番号 → Java の音の名前）
fn note_instrument(i: i32) -> &'static str {
    match i {
        1 => "block.note_block.basedrum",
        2 => "block.note_block.snare",
        3 => "block.note_block.hat",
        4 => "block.note_block.bass",
        5 => "block.note_block.flute",
        6 => "block.note_block.bell",
        7 => "block.note_block.guitar",
        8 => "block.note_block.chime",
        9 => "block.note_block.xylophone",
        10 => "block.note_block.iron_xylophone",
        11 => "block.note_block.cow_bell",
        12 => "block.note_block.didgeridoo",
        13 => "block.note_block.bit",
        14 => "block.note_block.banjo",
        15 => "block.note_block.pling",
        _ => "block.note_block.harp",
    }
}

/// LevelSoundEvent（名前・位置・data・エンティティ）→ SOUND
#[allow(clippy::too_many_arguments)]
fn level_sound(fx: &mut Fx, jp: &JP, data: &JavaData, shared: &Shared, name: &str, pos: [f32; 3], d: i32, entity: &str, baby: bool, uid: i64) {
    let t = tables();
    let short = entity.strip_prefix("minecraft:").unwrap_or(entity);
    // 雷の音は Java のクライアントが雷のエンティティから自分で鳴らす。雷の AddActor は近くのチャンクを持つ統合版の人にしか
    // 送られない（Java の人には来ない）ので、全員へ送られる雷の音で雷を出す（AddActor が同じ tick に来ていれば出さない）
    if short == "lightning_bolt" {
        if name == "thunder" && !fx.bolts.iter().any(|b| b.2 + 1 >= fx.tick) {
            let id = fx.disp_id() as u64;
            spawn_bolt(fx, jp, data, id, pos);
        }
        return;
    }
    // 牙が噛む音は、ENTITY_EVENT 4 でクライアントが鳴らす
    if short == "evocation_fang" && name == "fang" {
        return;
    }
    // 死ぬ音は ENTITY_EVENT 3 でクライアントが鳴らす（ほかの人・モブ）
    if name == "death" && !short.is_empty() && short != "player" {
        return;
    }
    // レコード: ジュークボックスの出来事（1010 = 曲を鳴らす（data は jukebox_song の番号）・1011 = 止める）。
    // Java 26.3 に無い曲（flurry は 26.4 から）は wait で代わりにする
    if let Some(disc) = name.strip_prefix("record.") {
        if disc == "null" {
            world_event(jp, data, 1011, pos, 0);
        } else if let Some(i) = data.registry_index("minecraft:jukebox_song", &format!("minecraft:{disc}")).or_else(|| data.registry_index("minecraft:jukebox_song", "minecraft:wait")) {
            world_event(jp, data, 1010, pos, i as i32);
        }
        return;
    }
    if name == "note" {
        let (inst, p) = (d >> 8, d & 0xff);
        if let Some(id) = java_sound(note_instrument(inst)) {
            sound_id(fx, jp, data, id, cat::BLOCK, pos, 3.0, 2f32.powf((p as f32 - 12.0) / 12.0));
        }
        // 音符の粒（count 0: xd が色）
        if let Some(ty) = particle_id("note") {
            particles_raw(jp, data, ty, "", [pos[0] as f64, pos[1] as f64 + 0.7, pos[2] as f64], [p as f32 / 24.0, 0.0, 0.0], 1.0, 0);
        }
        return;
    }
    if let Some(i) = name.strip_prefix("horn_call") {
        if let Some(id) = java_sound(&format!("item.goat_horn.sound.{i}")) {
            sound_id(fx, jp, data, id, cat::PLAYER, pos, 16.0, 1.0);
        }
        return;
    }
    // 焚き火・かまど・溶鉱炉・燻製器のパチパチは、Java のクライアントが自分で鳴らす（かまどは 12/25 まで二重に鳴っていた）
    if matches!(name, "block.campfire.crackle" | "block.furnace.lit" | "block.blastfurnace.fire_crackle" | "block.smoker.smoke") {
        return;
    }
    // 自分で掘る・壊す・置く・ブラシではく音はクライアントが鳴らす
    if matches!(name, "break" | "hit") && jp.own.dug(block_of(pos)) || matches!(name, "place" | "brush") && jp.own.put(block_of(pos)) {
        return;
    }
    // ブロックの音（data がブロック）
    if d > 0 && entity.is_empty() || matches!(name, "place" | "break" | "hit" | "step" | "fall" | "land" | "item.use.on") && d > 0 {
        if let Some(b) = shared.blocks.by_hash(d as u32) {
            let bn = b.name.strip_prefix("minecraft:").unwrap_or(&b.name);
            let ty = t.btype.get(bn).copied().unwrap_or_else(|| guess_block_sound(bn));
            if let Some(s) = t.blk.get(&(ty, name)).or_else(|| t.blk.get(&("stone", name))) {
                sound_id(fx, jp, data, s.id, cat::BLOCK, pos, s.vol, s.pitch);
                return;
            }
        }
    }
    let s = if !short.is_empty() { t.ent.get(&(short, name)).or_else(|| t.def.get(name)).or_else(|| t.ind.get(name)) } else { t.ind.get(name) };
    if let Some(s) = s.copied() {
        let c = if short == "player" { cat::PLAYER } else if short.is_empty() { cat::BLOCK } else { cat::NEUTRAL };
        let (id, pitch) = voiced(jp, short, name, baby, uid, s);
        sound_id(fx, jp, data, id, c, pos, s.vol, pitch);
    }
}

/// 子の声と声の種類。Java は音の名前が分かれている（entity.baby_pig.ambient・entity.cow_moody.ambient など）。子の声が無い種類は、
/// 声の高さを 1.5 倍にする（LivingEntity.getVoicePitch）
fn voiced(jp: &JP, short: &str, name: &str, baby: bool, uid: i64, s: Snd) -> (u32, f32) {
    let base = tables().sound_names.get(s.id as usize).copied().unwrap_or("");
    let rest = base.strip_prefix("entity.").and_then(|n| n.strip_prefix(short)).and_then(|n| n.strip_prefix('.'));
    if baby {
        if let Some(i) = rest.and_then(|r| java_sound(&format!("entity.baby_{short}.{r}"))) {
            return (i, s.pitch);
        }
        let high = ["ambient", "hurt", "mob.warning", "born", "angry", "haggle"].iter().any(|k| name.starts_with(k));
        return (s.id, if high { s.pitch * 1.5 } else { s.pitch });
    }
    let kind = jp.ents.get(&(uid as u64)).map_or("", |t| t.voice);
    let id = rest.filter(|_| !kind.is_empty()).and_then(|r| java_sound(&format!("entity.{short}_{kind}.{r}")));
    (id.unwrap_or(s.id), s.pitch)
}

/// blocks.json に無い新しいブロックの音の種類（名前から）
fn guess_block_sound(n: &str) -> &'static str {
    let has = |k: &str| n.contains(k);
    if has("planks") || has("log") || has("wood") || has("door") || has("fence") || has("sign") || has("chest") || has("barrel") || has("bookshelf") {
        "wood"
    } else if has("glass") || has("ice") {
        "glass"
    } else if has("wool") || has("carpet") {
        "cloth"
    } else if has("sand") || has("snow") && !has("snow_block") {
        "sand"
    } else if has("gravel") || has("dirt") || has("farmland") || has("clay") {
        "gravel"
    } else if has("grass") || has("leaves") || has("sapling") || has("flower") || has("moss") {
        "grass"
    } else if has("copper") {
        "copper"
    } else if has("iron") || has("gold") || has("_block") && (has("diamond") || has("emerald") || has("netherite")) {
        "metal"
    } else {
        "stone"
    }
}

// ---- 粒 ----

/// LEVEL_PARTICLES（粒の種類・中身は extra）
#[allow(clippy::too_many_arguments)]
pub(crate) fn particles_raw(jp: &JP, data: &JavaData, ty: u32, extra: &str, pos: [f64; 3], dist: [f32; 3], speed: f32, count: i32) {
    let mut w = pk!(data, "CLIENTBOUND_LEVEL_PARTICLES");
    w.varint(ty as i32);
    if !particle_data(&mut w, data, ty, extra) {
        return;
    }
    w.bool(false).bool(false).f64(pos[0]).f64(pos[1]).f64(pos[2]).f32(dist[0]).f32(dist[1]).f32(dist[2]).f32(speed).f32(speed).f32(speed).varint(count).varint(0);
    send(jp, w);
}

fn extra_get<'a>(extra: &'a str, key: &str) -> Option<&'a str> {
    extra.split(',').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

fn block_state_of(data: &JavaData, name: &str) -> u32 {
    data.blocks.iter().find(|b| b.name == name).map(|b| b.default).unwrap_or(data.stone)
}

/// 粒の中身（26.3 の ParticleTypes の STREAM_CODEC）。書けない種類なら false
fn particle_data(w: &mut W, data: &JavaData, ty: u32, extra: &str) -> bool {
    let t = tables();
    let name = t.particle.iter().find(|(_, v)| **v == ty).map(|(k, _)| *k).unwrap_or("");
    let color = |k: &str, d: u32| extra_get(extra, k).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).unwrap_or(d);
    let f = |k: &str, d: f32| extra_get(extra, k).and_then(|v| v.parse().ok()).unwrap_or(d);
    match name {
        "block" | "block_marker" | "falling_dust" | "dust_pillar" | "block_crumble" => {
            let st = match extra_get(extra, "state").and_then(|v| v.parse().ok()) {
                Some(s) => s,
                None => block_state_of(data, extra_get(extra, "block").unwrap_or("minecraft:stone")),
            };
            w.varint(st as i32);
        }
        "dust" => {
            w.i32(color("color", 0xff0000) as i32).f32(f("scale", 1.0).clamp(0.01, 4.0));
        }
        "dust_color_transition" => {
            w.i32(color("color", 0xffffff) as i32).i32(color("to", 0xffffff) as i32).f32(f("scale", 1.0).clamp(0.01, 4.0));
        }
        "entity_effect" | "tinted_leaves" | "flash" => {
            w.i32((0xff00_0000 | color("color", 0xffffff)) as i32);
        }
        "effect" | "instant_effect" => {
            w.i32(color("color", 0xffffff) as i32).f32(f("power", 1.0));
        }
        "dragon_breath" => {
            w.f32(f("power", 1.0));
        }
        "sculk_charge" => {
            w.f32(f("roll", 0.0));
        }
        "shriek" => {
            w.varint(f("delay", 0.0) as i32);
        }
        // 物のかけら: ItemStackTemplate（物の番号・数・足す部品・外す部品。26.3 の ItemParticleOption.streamCodec を javap で確かめた）
        "item" => match extra_get(extra, "item").and_then(|v| v.parse::<i32>().ok()) {
            // 空気（0）は書けない（ItemStackTemplate が空気を断り、読めないパケットになって切断される）
            Some(i) if i > 0 => {
                w.varint(i).varint(1).varint(0).varint(0);
            }
            _ => return false,
        },
        // 行き先へ飛ぶ粒: 行き先（double 3 つ）・色・時間（26.3 の TrailParticleOption.STREAM_CODEC を javap で確かめた）
        "trail" if extra_get(extra, "x").is_some() => {
            w.f64(f("x", 0.0) as f64).f64(f("y", 0.0) as f64).f64(f("z", 0.0) as f64);
            w.i32(color("color", 0xffffff) as i32).varint(f("time", 20.0) as i32);
        }
        // 中身の形が込み入ったもの（振動・間欠泉）は使わない
        "vibration" | "trail" | "geyser" | "geyser_base" | "geyser_poof" | "geyser_plume" => return false,
        _ => {}
    }
    true
}

/// 表の粒を 1 回出す（color で色を上書き）
pub(crate) fn vanilla(jp: &JP, data: &JavaData, p: &Part, pos: [f64; 3], color: Option<u32>) {
    let extra;
    let ex: &str = match color {
        Some(c) if matches!(p.name, "dust" | "entity_effect" | "effect" | "instant_effect" | "dust_color_transition") => {
            let scale = extra_get(p.extra, "scale").unwrap_or("1");
            extra = format!("color={c:06x},scale={scale}");
            &extra
        }
        _ => p.extra,
    };
    particles_raw(jp, data, p.ty, ex, pos, [p.spread; 3], p.speed, p.count.max(1));
}

/// LEVEL_EVENT（Java の番号・位置・data）
fn world_event(jp: &JP, data: &JavaData, ev: i32, pos: [f32; 3], d: i32) {
    let mut w = pk!(data, "CLIENTBOUND_LEVEL_EVENT");
    w.i32(ev).position([pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32]).i32(d).bool(false);
    send(jp, w);
}

fn named_sound(fx: &mut Fx, jp: &JP, data: &JavaData, name: &str, c: i32, pos: [f32; 3], vol: f32, pitch: f32) {
    if let Some(id) = java_sound(name) {
        sound_id(fx, jp, data, id, c, pos, vol, pitch);
    }
}

fn named_particles(jp: &JP, data: &JavaData, name: &str, extra: &str, pos: [f32; 3], spread: f32, speed: f32, count: i32) {
    if let Some(ty) = particle_id(name) {
        particles_raw(jp, data, ty, extra, [pos[0] as f64, pos[1] as f64, pos[2] as f64], [spread; 3], speed, count);
    }
}

/// 2009（ParticleGenericSpawn。1 回で 1 粒）→ Java の粒の名前と中身。下の 16 ビットが統合版の粒の種類、上が物の番号（iconcrack だけ）。
/// 前は全部を白い煙 6 つずつで見せていて、雪玉や卵のかけらも、村人の緑のきらきらも煙だった
fn generic_particle(d: i32, item: impl Fn(i16) -> Option<u32>) -> Option<(&'static str, String)> {
    Some(match d & 0xffff {
        // iconcrack: 物のかけら（卵）
        14 => ("item", format!("item={}", item((d >> 16) as i16)?)),
        // snowballpoof: 雪玉・ウィザーを呼び出した所。iceballbreak: フロストバイトの氷（Java に無いので雪玉の粒）
        15 | 105 => ("item_snowball", String::new()),
        // largeexplode: ムーシュルームの毛刈り（Java も explosion 1 つ）
        16 => ("explosion", String::new()),
        // villagerhappy: 仕事に就いた村人・仕事場
        41 => ("happy_villager", String::new()),
        _ => ("poof", String::new()),
    })
}

/// ActorEvent → ENTITY_EVENT（1 対 1 で済むもの。Java 26.3 の番号は EntityEvent と handleEntityEvent を javap で確かめた）。ほかの番号:
/// - 1（ウサギが跳ねる）・8・79（オオカミの水切り）は mob_look::events が体の印から送る。13・11・14（浮き）は 13 と ents.rs の stir で足りる
/// - 63（リード）は SET_ENTITY_LINK、69（落とし物の数）・76（大人になった）は entity data、74（クロスボウを込め終えた）は手の物の中身で伝わる
fn entity_event(ev: u8) -> Option<u8> {
    Some(match ev {
        6 => 6,
        7 => 7,
        10 => 10,
        16 => 16,
        19 => 11,
        20 => 34,
        21 => 18,
        22 => 13,
        23 => 14,
        // ウィッチの帽子の粒
        24 => 15,
        25 => 17,
        26 => 18,
        // シルバーフィッシュが石に潜る煙（Mob.spawnAnim）
        27 => 20,
        // ガーディアンのビームの音
        28 => 21,
        65 => 35,
        // イルカに魚をあげた（緑のきらきら。Dolphin）
        72 => 38,
        // 構えた槍が当たった: 突いた人の手応えと音（KineticWeapon.damageEntities → LivingEntity.onKineticHit）
        80 => 2,
        _ => return None,
    })
}

/// ActorEvent 57（食べている。d = 物の番号 << 16 | 種類）。統合版はクライアントが、届いた物のかけらと食べる音を出す
/// - 人: かけらは Java のクライアントが「手を使っている」の印から描く（LivingEntity.spawnItemParticles）。音はサーバーが送る
///   （Consumable.emitParticlesAndSounds）。自分の音は自分のクライアントが鳴らす
/// - キツネ: ENTITY_EVENT 45（くわえている物のかけら）と音（Fox.aiStep）
/// - ほか（餌をもらった動物）: Java には無いが、統合版の人に見えるのと同じに、口もとへかけらを出す
fn eating(fx: &mut Fx, jp: &JP, data: &JavaData, shared: &Shared, rid: u64, d: i32) {
    let Some(t) = jp.ents.get(&rid).filter(|_| rid != jp.rid) else { return };
    let is = |n: &str| super::ents::jtype_pub(data, n) == Some(t.ty);
    let item = shared.tables.name((d >> 16) as i16);
    if is("player") {
        let drink = match item {
            "minecraft:honey_bottle" => Some("item.honey_bottle.drink"),
            "minecraft:potion" | "minecraft:milk_bucket" | "minecraft:ominous_bottle" => Some("entity.generic.drink"),
            _ => None,
        };
        let (vol, pitch) = match drink {
            Some(_) => (0.5, 0.9 + fx.f() * 0.1),
            None => (if fx.rand() & 1 == 0 { 0.5 } else { 1.0 }, 1.0 + (fx.f() - fx.f()) * 0.2),
        };
        named_sound(fx, jp, data, drink.unwrap_or("entity.generic.eat"), cat::PLAYER, t.pos, vol, pitch);
    } else if is("fox") {
        let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
        w.i32(super::ents::eid(rid)).u8(45);
        send(jp, w);
        named_sound(fx, jp, data, "entity.fox.eat", cat::NEUTRAL, t.pos, 1.0, 1.0);
    } else if let Some(i) = data.item_of(item, (d & 0xffff) as u32) {
        named_particles(jp, data, "item", &format!("item={i}"), t.mouth(data), 0.08, 0.05, 8);
    }
}

/// ActorEvent 38（高い所から落ちて着いた土ぼこり）: 足もとのブロックのかけら（LivingEntity.checkFallDamage。数は 3 を 1 つ超えて落ちた時の
/// 40。落ちた高さは届かない）
fn land_dust(jp: &JP, data: &JavaData, shared: &Shared, at: [f32; 3]) {
    let Some(wd) = shared.world_in(jp.dim) else { return };
    // 見せている位置は着く前の tick のことがあるので、少し下まで探す
    let (x, y, z) = (at[0].floor() as i32, (at[1] - 0.2).floor() as i32, at[2].floor() as i32);
    for y in (y - 3..=y).rev() {
        let Some(b) = wd.block_at([x, y, z], &shared.blocks, shared.air, shared.fallback_block) else { return };
        let st = data.state_of(b);
        if st != data.air {
            named_particles(jp, data, "block", &format!("state={st}"), [at[0], at[1].min(y as f32 + 1.0), at[2]], 0.0, 0.15, 40);
            return;
        }
    }
}

/// 釣りの浮きのまわりの水の動き（26.3 の FishingHook.catchingFish の sendParticles と同じ値。数 0 は、広がりの欄がそのまま速さになる）
pub(crate) fn stir(jp: &JP, data: &JavaData, s: crate::game::mobs::fishing::Stir) {
    use crate::game::mobs::fishing::Stir;
    let put = |name: &str, at: [f32; 3], dist: [f32; 3], speed: f32, n: i32| {
        if let Some(ty) = particle_id(name) {
            particles_raw(jp, data, ty, "", at.map(f64::from), dist, speed, n);
        }
    };
    match s {
        Stir::Fish(at, [sin, cos], bubble) => {
            if bubble {
                put("bubble", [at[0], at[1] - 0.1, at[2]], [sin, 0.1, cos], 0.0, 1);
            }
            put("fishing", at, [cos * 0.04, 0.01, -sin * 0.04], 1.0, 0);
            put("fishing", at, [-cos * 0.04, 0.01, sin * 0.04], 1.0, 0);
        }
        Stir::Splash(at, n) => put("splash", at, [0.1, 0.0, 0.1], 0.0, n),
    }
}

/// クリーキングと心臓の間の粒（26.3 の CreakingHeartBlockEntity.emitParticles）: クリーキングの体の箱の中と、心臓のマスの中のでたらめな
/// 所を結ぶ。心臓へ向かう物は灰色、クリーキングへ向かう物は橙。mob は体の真ん中、heart はマスの角
fn heart_trail(fx: &mut Fx, jp: &JP, data: &JavaData, mob: [f32; 3], heart: [f32; 3], to_heart: i32, to_mob: i32) {
    let Some(ty) = particle_id("trail") else { return };
    let (to_heart, to_mob) = (to_heart.clamp(0, 64), to_mob.clamp(0, 64));
    for k in 0..to_heart + to_mob {
        let mut part = |w: f32| (fx.rand() % 1024) as f32 / 1024.0 * w;
        let a = [mob[0] - 0.45 + part(0.9), mob[1] - 1.35 + part(2.7), mob[2] - 0.45 + part(0.9)];
        let b = heart.map(|v| v + part(1.0));
        let time = 10 + part(40.0) as i32;
        let (from, to, color) = if k < to_heart { (a, b, "5f5f5f") } else { (b, a, "fc7812") };
        let extra = format!("x={},y={},z={},color={color},time={time}", to[0], to[1], to[2]);
        particles_raw(jp, data, ty, &extra, from.map(|v| v as f64), [0.0; 3], 0.0, 1);
    }
}

/// LevelEvent（統合版の番号）
fn level_event(fx: &mut Fx, jp: &JP, data: &JavaData, shared: &Shared, ev: i32, pos: [f32; 3], d: i32) {
    // 自分で壊した粒と音（2001）・自分のひび（3600/3601）はクライアントが出す。壊れた（2001）ら掘り終わり
    if matches!(ev, 2001 | 3600 | 3601) && jp.own.dug(block_of(pos)) {
        if ev == 2001 {
            jp.own.done(block_of(pos));
        }
        return;
    }
    match ev {
        // 音
        1000 => world_event(jp, data, 1000, pos, 0),
        1001 => world_event(jp, data, 1001, pos, 0),
        1002 => world_event(jp, data, 1002, pos, 0),
        1004 => named_sound(fx, jp, data, "block.fire.extinguish", cat::BLOCK, pos, 0.5, 2.6),
        1005 => named_sound(fx, jp, data, "entity.tnt.primed", cat::BLOCK, pos, 1.0, 1.0),
        1007 => world_event(jp, data, 1015, pos, 0),
        1008 => world_event(jp, data, 1016, pos, 0),
        1009 => world_event(jp, data, 1018, pos, 0),
        1010 => world_event(jp, data, 1019, pos, 0),
        1012 => world_event(jp, data, 1021, pos, 0),
        1016 => world_event(jp, data, 1026, pos, 0),
        1017 => world_event(jp, data, 1027, pos, 0),
        1018 | 1032 => named_sound(fx, jp, data, "entity.enderman.teleport", cat::NEUTRAL, pos, 1.0, 1.0),
        1020 => world_event(jp, data, 1029, pos, 0),
        1021 => world_event(jp, data, 1030, pos, 0),
        1022 => world_event(jp, data, 1031, pos, 0),
        1030 => named_sound(fx, jp, data, "entity.item.pickup", cat::PLAYER, pos, 0.2, 1.0),
        1040 => named_sound(fx, jp, data, "entity.item_frame.add_item", cat::BLOCK, pos, 1.0, 1.0),
        1041 => named_sound(fx, jp, data, "entity.item_frame.break", cat::BLOCK, pos, 1.0, 1.0),
        1042 => named_sound(fx, jp, data, "entity.item_frame.place", cat::BLOCK, pos, 1.0, 1.0),
        1043 => named_sound(fx, jp, data, "entity.item_frame.remove_item", cat::BLOCK, pos, 1.0, 1.0),
        1044 => named_sound(fx, jp, data, "entity.item_frame.rotate_item", cat::BLOCK, pos, 1.0, 1.0),
        1050 | 1051 => named_sound(fx, jp, data, "entity.experience_orb.pickup", cat::PLAYER, pos, 0.1, 1.0),
        1052 => named_sound(fx, jp, data, "item.totem.use", cat::PLAYER, pos, 1.0, 1.0),
        1060 => named_sound(fx, jp, data, "entity.armor_stand.break", cat::NEUTRAL, pos, 1.0, 1.0),
        1061 => named_sound(fx, jp, data, "entity.armor_stand.hit", cat::NEUTRAL, pos, 1.0, 1.0),
        1062 => named_sound(fx, jp, data, "entity.armor_stand.fall", cat::NEUTRAL, pos, 1.0, 1.0),
        1063 => named_sound(fx, jp, data, "entity.armor_stand.place", cat::NEUTRAL, pos, 1.0, 1.0),
        1064 => world_event(jp, data, 1045, pos, 0),
        1065 => named_sound(fx, jp, data, "item.dye.use", cat::PLAYER, pos, 1.0, 1.0),
        1066 => named_sound(fx, jp, data, "item.ink_sac.use", cat::PLAYER, pos, 1.0, 1.0),
        // 粒
        2000 => world_event(jp, data, 2000, pos, d.clamp(0, 5)),
        2001 => {
            // 壊れる破片と音（Java の状態）
            let st = data.state_of(d as u32);
            if st != data.air {
                world_event(jp, data, 2001, pos, st as i32);
            }
        }
        2002 => world_event(jp, data, 2002, pos, d & 0xff_ffff),
        2003 => world_event(jp, data, 2003, pos, 0),
        2004 => world_event(jp, data, 2004, pos, 0),
        2005 | 1505 => world_event(jp, data, 1505, pos, if d > 0 { d } else { 15 }),
        // エルダーガーディアンの幽霊（boss.rs）
        2006 => send(jp, super::boss::elder_curse(data)),
        2007 => named_particles(jp, data, "poof", "", pos, 0.3, 0.02, 10),
        2008 => named_particles(jp, data, "angry_villager", "", pos, 0.3, 0.0, 3),
        2009 => {
            // スプラッシュポーションの瓶のかけらは、Java では 2002 が一緒に出す
            let item = |id: i16| Some(shared.tables.name(id)).filter(|n| *n != "minecraft:splash_potion").and_then(|n| data.item_of(n, 0));
            if let Some((name, extra)) = generic_particle(d, item) {
                named_particles(jp, data, name, &extra, pos, 0.0, 0.02, 1);
            }
        }
        2010 => world_event(jp, data, 2015, pos, 0),
        2012 => named_particles(jp, data, "crit", "", pos, 0.3, 0.3, 10),
        2013 => named_particles(jp, data, "portal", "", pos, 0.3, 0.5, 20),
        2014 | 2021 => {
            let st = data.state_of(d as u32);
            if st != data.air {
                named_particles(jp, data, "block", &format!("state={st}"), pos, 0.25, 0.1, if ev == 2014 { 4 } else { 20 });
            }
        }
        2015 => named_particles(jp, data, "bubble", "", pos, 0.2, 0.05, 6),
        2016 | 2020 => world_event(jp, data, 2009, pos, 0),
        2017 => named_particles(jp, data, "block", "block=minecraft:oak_planks", pos, 0.25, 0.05, 30),
        2018 | 2019 => named_particles(jp, data, "item_snowball", "", pos, 0.2, 0.05, 8),
        2022 => named_particles(jp, data, "poof", "", pos, 0.6, 0.1, 10),
        2023 => named_particles(jp, data, "portal", "", pos, 0.2, 0.2, 8),
        2025 => named_particles(jp, data, if d >= 2 { "explosion_emitter" } else { "explosion" }, "", pos, 0.0, 0.0, 1),
        2026 => named_particles(jp, data, "explosion", "", pos, 0.5, 0.0, 3),
        2029 => world_event(jp, data, 1501, pos, 0),
        2030 => world_event(jp, data, 3003, pos, 0),
        2031 => world_event(jp, data, 3004, pos, 0),
        2032 => world_event(jp, data, 3005, pos, 0),
        2033 => world_event(jp, data, 3002, pos, -1),
        2035 => world_event(jp, data, 3007, pos, 0),
        2039 => named_particles(jp, data, "sonic_boom", "", pos, 0.0, 0.0, 1),
        2040 => named_particles(jp, data, "dust_plume", "", pos, 0.2, 0.02, 6),
        // クリーキングが崩れた（mobs/heart.rs）: 原木のかけら 100・心臓のかけら 10 と、消える音（26.3 の Creaking.tearDown）。
        // あとから来る音 death は、死ぬ時の音をクライアントが鳴らすので level_sound が捨てる
        16478 => {
            use crate::game::blocks::state;
            let heart = state::of(&shared.blocks, "minecraft:creaking_heart", &[("creaking_heart_state", state::V::S("awake"))]).map_or(data.stone, |b| data.state_of(b));
            if let Some(ty) = particle_id("block_crumble") {
                let (at, wide) = (pos.map(|v| v as f64), [0.27, 0.81, 0.27]);
                particles_raw(jp, data, ty, "block=minecraft:pale_oak_wood", at, wide, 0.0, 100);
                particles_raw(jp, data, ty, &format!("state={heart}"), at, wide, 0.0, 10);
            }
            named_sound(fx, jp, data, "entity.creaking.death", cat::NEUTRAL, pos, 1.0, 1.0);
        }
        // ひび（統合版は 1 tick あたりの進み 65535/時間）
        3600 => {
            let p = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
            let ticks = if d > 0 { 65535.0 / d as f32 } else { 20.0 };
            fx.cracks.retain(|c| c.0 != p);
            fx.cracks.push((p, fx.tick, ticks, -1));
        }
        3601 => {
            let p = [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32];
            if let Some(i) = fx.cracks.iter().position(|c| c.0 == p) {
                let c = fx.cracks.remove(i);
                crack(jp, data, c.0, -1);
            }
        }
        _ => {}
    }
}

/// BLOCK_DESTRUCTION（壊している人の番号の代わりに位置から作った番号）
/// 鐘が揺れる: 統合版のブロックエンティティ Bell（Ringing 1・Direction 横向き 0 南・1 西・2 北・3 東）→ BLOCK_EVENT 1（Java の向き 2 北・3 南・4 西・5 東）
pub(crate) fn bell(jp: &JP, data: &JavaData, p: [i32; 3], be: &crate::proto::nbt::Compound) {
    if be.str("id") != Some("Bell") || !matches!(be.get("Ringing"), Some(crate::proto::nbt::Value::Byte(1))) {
        return;
    }
    let dir = match be.get("Direction") {
        Some(crate::proto::nbt::Value::Int(d)) => *d,
        _ => 0,
    };
    let Some(bi) = data.blocks.iter().position(|b| b.name == "minecraft:bell") else { return };
    let mut w = pk!(data, "CLIENTBOUND_BLOCK_EVENT");
    w.position(p).u8(1).u8([3, 4, 2, 5][(dir & 3) as usize]).varint(bi as i32);
    send(jp, w);
}

fn crack(jp: &JP, data: &JavaData, p: [i32; 3], stage: i8) {
    let id = -((((p[0] as i64 & 0xfff) << 20) ^ ((p[2] as i64 & 0xfff) << 8) ^ (p[1] as i64 & 0xff)) as i32 | 1);
    let mut w = pk!(data, "CLIENTBOUND_BLOCK_DESTRUCTION");
    w.varint(id).position(p).i8(stage);
    send(jp, w);
}

/// 統合版のパケット 1 つ（長さを外したもの）。読み替えたら true
pub(crate) fn handle(fx: &mut Fx, jp: &JP, data: &JavaData, shared: &Shared, p: &[u8]) -> bool {
    let mut r = crate::proto::io::Reader::new(p);
    let Ok(id) = crate::proto::batch::read_header(&mut r) else { return false };
    let res: crate::proto::io::Result<bool> = (|| {
        match id {
            300 => {
                // CameraInstruction（camera.rs）
                super::camera::handle(fx, jp, data, &mut r)?;
            }
            40 => {
                // SetActorMotion（runtime id・速度・tick）。自分の分だけ（ほかのエンティティの位置は play::sync が送る）
                let rid = r.varu64()?;
                let v = r.vec3()?;
                if rid == jp.rid {
                    let mut w = pk!(data, "CLIENTBOUND_SET_ENTITY_MOTION");
                    w.varint(super::ents::eid(rid));
                    lp_vec3(&mut w, [v[0] as f64, v[1] as f64, v[2] as f64]);
                    send(jp, w);
                }
            }
            25 => {
                let ev = r.vari32()?;
                let pos = r.vec3()?;
                let d = r.vari32()?;
                level_event(fx, jp, data, shared, ev, pos, d);
            }
            124 => {
                // LevelEventGeneric: 9816 はクリーキングと心臓の間の粒（mobs/heart.rs）。眠っている人数（9801）などは play::bedrock_message
                if r.vari32()? != 9816 {
                    return Ok(false);
                }
                const PLACE: [&str; 6] = ["CreakingX", "CreakingY", "CreakingZ", "HeartX", "HeartY", "HeartZ"];
                let (mut to_heart, mut to_mob, mut at) = (0, 0, [0.0f32; 6]);
                loop {
                    let ty = r.u8()?;
                    if ty == 0 {
                        break;
                    }
                    let name = r.string()?;
                    match ty {
                        3 => {
                            let v = r.vari32()?;
                            match name.as_str() {
                                "HeartAmount" => to_heart = v,
                                "CreakingAmount" => to_mob = v,
                                _ => {}
                            }
                        }
                        5 => {
                            let v = r.f32()?;
                            if let Some(i) = PLACE.iter().position(|k| *k == name) {
                                at[i] = v;
                            }
                        }
                        _ => return Ok(true),
                    }
                }
                heart_trail(fx, jp, data, [at[0], at[1], at[2]], [at[3], at[4], at[5]], to_heart, to_mob);
            }
            123 => {
                let name = r.string()?;
                let pos = r.vec3()?;
                let d = r.vari32()?;
                let ent = r.string()?;
                let baby = r.bool()?;
                let _no_volume = r.bool()?;
                let uid = r.i64()?;
                level_sound(fx, jp, data, shared, &name, pos, d, if ent == ":" { "" } else { &ent }, baby, uid);
            }
            86 => {
                let name = r.string()?;
                let bp = r.block_pos()?;
                let vol = r.f32()?;
                let pitch = r.f32()?;
                let pos = [bp[0] as f32 / 8.0, bp[1] as f32 / 8.0, bp[2] as f32 / 8.0];
                match tables().play.get(name.as_str()).copied().or_else(|| java_sound(&name)) {
                    Some(id) => sound_id(fx, jp, data, id, cat::MASTER, pos, vol, pitch),
                    None => sound_custom(fx, jp, data, &name, cat::MASTER, pos, vol, pitch),
                }
            }
            87 => {
                let name = r.string()?;
                let all = r.bool()?;
                let mut w = pk!(data, "CLIENTBOUND_STOP_SOUND");
                if all || name.is_empty() {
                    w.u8(0);
                } else {
                    let jn = match tables().play.get(name.as_str()) {
                        Some(&i) => format!("minecraft:{}", tables().sound_names.get(i as usize).copied().unwrap_or("")),
                        None => res_name(&name),
                    };
                    w.u8(2).string(&jn);
                }
                send(jp, w);
            }
            118 => {
                let dim = r.u8()?;
                let _uid = r.vari64()?;
                let pos = r.vec3()?;
                let name = r.string()?;
                let molang = if r.remaining() > 0 && r.bool()? { Some(r.string()?) } else { None };
                if dim as i32 == jp.dim || dim == 0 && jp.dim == 0 {
                    particle_effect(fx, jp, data, &name, pos, molang.as_deref());
                }
            }
            44 => {
                // Animate: 4 クリティカル・5 魔法のクリティカル → ANIMATE 1・2（26.3: 0 起きる・1・2）。
                // 1 腕を振る・3 起きるは ents.rs（observe）が送る（腕振りは SWING_ANIMATION）
                let action = r.u8()?;
                let rid = r.varu64()?;
                let a = match action {
                    4 => 1,
                    5 => 2,
                    _ => return Ok(false),
                };
                let mut w = pk!(data, "CLIENTBOUND_ANIMATE");
                w.varint(super::ents::eid(rid)).u8(a);
                send(jp, w);
            }
            27 => {
                // ActorEvent → ENTITY_EVENT（痛がる・死ぬは play::sync の体力の変化で送る）
                let rid = r.varu64()?;
                let ev = r.u8()?;
                // 4（攻撃）は ents.rs（observe）が送る（ゴーレム等は ENTITY_EVENT 4・ほかは腕を振る）
                if ev == 4 {
                    return Ok(false);
                }
                // 釣りの浮きにかかった（13 = FISH_HOOK_HOOK）: Java のサーバーと同じく泡と釣りの粒を 6 個ずつ（浮きの 0.5 上・広がり 0.25）。
                // Java の人はこの粒を見て巻く（mineflayer の bot.fish も「6 個の fishing/bubble」を待つ）
                if ev == 13 {
                    let hook = super::ents::jtype_pub(data, "fishing_bobber");
                    if std::env::var_os("KARO_JAVA_DEBUG").is_some() {
                        eprintln!("java: 浮き {rid} にかかった（種類 {:?}・見えている {:?}）", hook, jp.ents.get(&rid).map(|t| t.ty));
                    }
                    if let Some(t) = jp.ents.get(&rid).filter(|t| Some(t.ty) == hook) {
                        let p = [t.pos[0] as f64, t.pos[1] as f64 + 0.5, t.pos[2] as f64];
                        for name in ["bubble", "fishing"] {
                            if let Some(ty) = particle_id(name) {
                                particles_raw(jp, data, ty, "", p, [0.25, 0.0, 0.25], 0.2, 6);
                            }
                        }
                    }
                    return Ok(true);
                }
                // エルダーガーディアンの呪い（付けられた本人にだけ届く: guardian.rs）
                if ev == 35 {
                    send(jp, super::boss::elder_curse(data));
                    return Ok(true);
                }
                // ウォーデンが振動を聞いた: 触角（TENDRILS_SHIVER 61）と音。統合版はどちらもクライアントが出す
                if ev == 77 {
                    let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
                    w.i32(super::ents::eid(rid)).u8(61);
                    send(jp, w);
                    if let (Some(p), Some(id)) = (jp.ents.get(&rid).map(|t| t.pos), java_sound("entity.warden.tendril_clicks")) {
                        sound_id(fx, jp, data, id, cat::NEUTRAL, p, 5.0, 1.0);
                    }
                    return Ok(true);
                }
                // イカの墨: Java はサーバーが粒と音を送る
                if ev == 15 {
                    if let Some((p, ty)) = jp.ents.get(&rid).map(|t| (t.pos, t.ty)) {
                        let glow = Some(ty) == super::ents::jtype_pub(data, "glow_squid");
                        if let Some(k) = particle_id(if glow { "glow_squid_ink" } else { "squid_ink" }) {
                            particles_raw(jp, data, k, "", [p[0] as f64, p[1] as f64 + 0.4, p[2] as f64], [0.2; 3], 0.1, 30);
                        }
                        if let Some(id) = java_sound(if glow { "entity.glow_squid.squirt" } else { "entity.squid.squirt" }) {
                            sound_id(fx, jp, data, id, cat::NEUTRAL, p, 0.4, 1.0);
                        }
                    }
                    return Ok(true);
                }
                match ev {
                    57 => {
                        eating(fx, jp, data, shared, rid, r.vari32()?);
                        return Ok(true);
                    }
                    38 => {
                        if let Some(t) = jp.ents.get(&rid) {
                            land_dust(jp, data, shared, t.pos);
                        }
                        return Ok(true);
                    }
                    // 子供に食べさせた: 26.3 はサーバーが 4 tick ごとに 10 回、体のまわりへ緑のきらきらを 1 つずつ送る（AgeableMob.aiStep の
                    // forcedAgeTimer）。ここでは 10 個をまとめて出す（体は大人の半分）
                    60 => {
                        if let Some(t) = jp.ents.get(&rid) {
                            let [w, h] = t.size(data);
                            if let Some(ty) = particle_id("happy_villager") {
                                let at = [t.pos[0] as f64, (t.pos[1] + h * 0.25 + 0.5) as f64, t.pos[2] as f64];
                                particles_raw(jp, data, ty, "", at, [w * 0.25, h * 0.15, w * 0.25], 0.0, 10);
                            }
                        }
                        return Ok(true);
                    }
                    _ => {}
                }
                if let Some(j) = entity_event(ev) {
                    let mut w = pk!(data, "CLIENTBOUND_ENTITY_EVENT");
                    w.i32(super::ents::eid(rid)).u8(j);
                    send(jp, w);
                }
            }
            26 => {
                // BlockEvent（チェストのふた: type 1・data 開いている数）
                let p = r.block_pos()?;
                let ty = r.vari32()?;
                let d = r.vari32()?;
                if let Some(w0) = shared.world_in(jp.dim) {
                    if let Some(b) = w0.block_at(p, &shared.blocks, shared.air, shared.fallback_block) {
                        let st = data.state_of(b);
                        if let Some(&bi) = data.state_block.get(st as usize) {
                            let mut w = pk!(data, "CLIENTBOUND_BLOCK_EVENT");
                            w.position(p).u8(ty as u8).u8(d.clamp(0, 255) as u8).varint(bi as i32);
                            send(jp, w);
                        }
                    }
                }
            }
            17 => {
                let item = r.varu64()?;
                let taker = r.varu64()?;
                // 数: 落ちている物の中身の控え（ents.rs の Tracked.item は (番号 << 8 | 数) ^ (部品 << 32)。下 8 ビットが数）
                let n = jp.ents.get(&item).map(|t| (t.item & 0xff) as i32).filter(|&n| n > 0).unwrap_or(1);
                let mut w = pk!(data, "CLIENTBOUND_TAKE_ITEM_ENTITY");
                w.varint(super::ents::eid(item)).varint(super::ents::eid(taker)).varint(n);
                send(jp, w);
            }
            31 => {
                // MobEquipment: 魔女が薬を持った = 飲み始め（Witch.aiStep は持つのと同じ tick に鳴らす）。ほかは見た目の側（ents.rs）が送る
                let rid = r.varu64()?;
                let item = r.i16()?;
                let witch = super::ents::jtype_pub(data, "witch");
                if let Some(p) = jp.ents.get(&rid).filter(|t| Some(t.ty) == witch).map(|t| t.pos) {
                    if shared.tables.name(item) == "minecraft:potion" {
                        let pitch = 0.8 + fx.f() * 0.4;
                        named_sound(fx, jp, data, "entity.witch.drink", cat::HOSTILE, p, 1.0, pitch);
                    }
                }
                return Ok(false);
            }
            176 => {
                let item = r.string()?;
                let ticks = r.vari32()?;
                let mut w = pk!(data, "CLIENTBOUND_COOLDOWN");
                w.string(&cooldown_group(&item)).varint(ticks.max(0));
                send(jp, w);
            }
            13 => {
                // AddActor: 雷だけ
                let _uid = r.vari64()?;
                let rid = r.varu64()?;
                let ident = r.string()?;
                if ident != "minecraft:lightning_bolt" {
                    return Ok(false);
                }
                let pos = r.vec3()?;
                spawn_bolt(fx, jp, data, rid, pos);
            }
            14 => {
                let uid = r.vari64()?;
                if let Some(i) = fx.bolts.iter().position(|b| b.0 as i64 == uid) {
                    fx.bolts.remove(i);
                    remove_entities(jp, data, &[super::ents::eid(uid as u64)]);
                    return Ok(true);
                }
                return Ok(false);
            }
            85 => {
                let addr = r.string()?;
                let port = r.u16()?;
                transfer(jp, data, &addr, port);
            }
            _ => return Ok(false),
        }
        Ok(true)
    })();
    res.unwrap_or(matches!(id, 40 | 25 | 123 | 86 | 87 | 118 | 26 | 17 | 176 | 85 | 300))
}

/// 雷のエンティティ（Java の lightning_bolt = 78。jar の EntityType の番号）
fn spawn_bolt(fx: &mut Fx, jp: &JP, data: &JavaData, id: u64, pos: [f32; 3]) {
    let mut uuid = [0u8; 16];
    uuid[..8].copy_from_slice(&fx.rand().to_be_bytes());
    uuid[8..].copy_from_slice(&id.to_be_bytes());
    let mut w = pk!(data, "CLIENTBOUND_ADD_ENTITY");
    w.varint(super::ents::eid(id)).uuid(&uuid).varint(78);
    w.f64(pos[0] as f64).f64(pos[1] as f64).f64(pos[2] as f64).u8(0).u8(0).u8(0).u8(0).varint(0);
    send(jp, w);
    fx.bolts.push((id, fx.tick + 40, fx.tick));
}

pub(crate) fn remove_entities(jp: &JP, data: &JavaData, ids: &[i32]) {
    let mut w = pk!(data, "CLIENTBOUND_REMOVE_ENTITIES");
    w.varint(ids.len() as i32);
    for &i in ids {
        w.varint(i);
    }
    send(jp, w);
}

/// SpawnParticleEffect（名前・位置・MoLang の値）
fn particle_effect(fx: &mut Fx, jp: &JP, data: &JavaData, name: &str, pos: [f32; 3], molang: Option<&str>) {
    let vars = molang.map(molang_vars).unwrap_or_default();
    let color = molang_color(&vars);
    let at = [pos[0] as f64, pos[1] as f64, pos[2] as f64];
    if let Some(p) = vanilla_part(name) {
        vanilla(jp, data, p, at, color);
        return;
    }
    super::custom::spawn(fx, jp, data, name, pos, color, &vars);
}

/// MoLang の値（JSON。BDS の形 [{"name":"variable.x","value":{"type":"float"|"member_array",…}}]）を
/// ("variable.x", f) / ("variable.color.r", f) の並びにする。"v." は "variable." に直す
fn molang_vars(j: &str) -> Vec<(String, f32)> {
    let mut out = vec![];
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(j.trim()) else { return out };
    for e in &arr {
        let Some(n) = e.get("name").and_then(|x| x.as_str()) else { continue };
        let n = if let Some(r) = n.strip_prefix("v.") { format!("variable.{r}") } else { n.to_string() };
        let v = e.get("value");
        match v.and_then(|v| v.get("type")).and_then(|t| t.as_str()) {
            Some("float") => {
                if let Some(f) = v.and_then(|v| v.get("value")).and_then(|x| x.as_f64()) {
                    out.push((n, f as f32));
                }
            }
            Some("member_array") => {
                for m in v.and_then(|v| v.get("value")).and_then(|x| x.as_array()).into_iter().flatten() {
                    let k = m.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    if let Some(f) = m.pointer("/value/value").and_then(|x| x.as_f64()) {
                        out.push((format!("{n}.{}", k.trim_start_matches('.')), f as f32));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// variable.color の r・g・b（0..1）→ RRGGBB（無い成分は 1）
fn molang_color(vars: &[(String, f32)]) -> Option<u32> {
    let get = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| *v);
    let (r, g, b) = (get("variable.color.r"), get("variable.color.g"), get("variable.color.b"));
    if r.is_none() && g.is_none() && b.is_none() {
        return None;
    }
    let c = |f: Option<f32>| (f.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u32;
    Some(c(r) << 16 | c(g) << 8 | c(b))
}

/// Transfer（統合版の行き先 → Java の行き先）。KARO_JAVA_TRANSFER="統合版の名前:口=Java の名前:口,…"（名前は * で何でも）。
/// 無ければ同じ名前で KARO_JAVA_TRANSFER_PORT（その口が Java の Server List Ping に答えたときだけ移す。transfer_probe.rs）。どちらも無ければ動かさずに知らせる
fn transfer(jp: &JP, data: &JavaData, addr: &str, port: u16) {
    // 中継（proxy.rs）で扱えるものは poll へ回す（中継されて来た人・中継元の表にある行き先）
    if jp.forwarded || super::proxy::resolve(addr, port).is_some() {
        super::request_transfer(jp.conn, addr, port);
        return;
    }
    let map = std::env::var("KARO_JAVA_TRANSFER").unwrap_or_default();
    let mut to: Option<(String, i32)> = None;
    for e in map.split(',').filter(|s| !s.is_empty()) {
        let Some((from, dst)) = e.split_once('=') else { continue };
        let Some((fh, fp)) = from.rsplit_once(':') else { continue };
        let Some((dh, dp)) = dst.rsplit_once(':') else { continue };
        if (fh == "*" || fh.eq_ignore_ascii_case(addr)) && fp.parse::<u16>().ok() == Some(port) {
            to = Some((if dh == "*" { addr.to_string() } else { dh.to_string() }, dp.parse().unwrap_or(25565)));
            break;
        }
    }
    if to.is_none() {
        if let Some(p) = std::env::var("KARO_JAVA_TRANSFER_PORT").ok().and_then(|p| p.parse::<u16>().ok()) {
            // 同じ名前で口だけ替える: 行き先が karo でないこともあるので、Java の口が答えるか確かめてから（transfer_probe.rs）
            super::transfer_probe::go(jp.tx.clone(), jp.name.clone(), addr.to_string(), p, (addr.to_string(), port));
            return;
        }
    }
    match to {
        Some((h, p)) => {
            eprintln!("java: {} を {h}:{p} へ移す（統合版の行き先 {addr}:{port}）", jp.name);
            let mut w = pk!(data, "CLIENTBOUND_TRANSFER");
            w.string(&h).varint(p);
            send(jp, w);
        }
        None => {
            eprintln!("java: {} の移動先 {addr}:{port} に Java の口が決まっていない（KARO_JAVA_TRANSFER）", jp.name);
            let mut w = pk!(data, "CLIENTBOUND_SYSTEM_CHAT");
            w.text(&format!("§cこの行き先（{addr}:{port}）は Java 版ではまだ移れません")).bool(false);
            send(jp, w);
        }
    }
}

/// 毎 tick: 天気・ひびの進み・雷を消す・独自の粒の動き
pub(crate) fn tick(fx: &mut Fx, jp: &JP, data: &JavaData, shared: &Shared) {
    fx.tick += 1;
    // 天気（ネザー・エンドは降らない。次元が変わると Java のクライアントは天気を忘れるので送り直す）
    let (rain, thunder) = {
        let w = shared.ws.weather.lock().unwrap_or_else(|e| e.into_inner());
        (w.rain, w.thunder)
    };
    let now = (rain, thunder, jp.dim);
    if fx.weather != Some(now) {
        let first = fx.weather.is_none() || fx.weather.is_some_and(|w| w.2 != jp.dim);
        let was_rain = fx.weather.is_some_and(|w| w.0) && !first;
        let ge = |r: u8, v: f32| {
            let mut w = pk!(data, "CLIENTBOUND_GAME_EVENT");
            w.u8(r).f32(v);
            send(jp, w);
        };
        if rain != was_rain || first {
            ge(if rain { 1 } else { 2 }, 0.0);
            ge(7, if rain { 1.0 } else { 0.0 });
        }
        ge(8, if thunder && rain { 1.0 } else { 0.0 });
        fx.weather = Some(now);
    }
    // ひび
    let t = fx.tick;
    for c in fx.cracks.iter_mut() {
        let st = (((t - c.1) as f32 / c.2.max(1.0)) * 10.0).floor().clamp(0.0, 9.0) as i8;
        if st != c.3 {
            c.3 = st;
            crack(jp, data, c.0, st);
        }
    }
    fx.cracks.retain(|c| t - c.1 < 20 * 60);
    // 雷（RemoveActor が来なかったとき）
    let old: Vec<i32> = fx.bolts.iter().filter(|b| b.1 <= t).map(|b| b.0 as i32).collect();
    if !old.is_empty() {
        fx.bolts.retain(|b| b.1 > t);
        remove_entities(jp, data, &old);
    }
    super::custom::tick(fx, jp, data);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lp_vec3_small_and_big() {
        let mut w = W::new();
        lp_vec3(&mut w, [0.0, 0.0, 0.0]);
        assert_eq!(w.0, vec![0]);
        let mut w = W::new();
        lp_vec3(&mut w, [0.4, 0.36, -0.4]);
        assert_eq!(w.0.len(), 6);
        assert_eq!(w.0[0] & 7, 1);
        let mut w = W::new();
        lp_vec3(&mut w, [5.0, 0.0, 0.0]);
        assert_eq!(w.0.len(), 7);
    }

    /// 触った所（INTERACT の location）などの読み方: 書いた物がそのまま戻る
    #[test]
    fn lp_vec3_reads_back() {
        for v in [[0.0f64; 3], [0.4, 0.36, -0.4], [-0.25, 1.62, 0.1], [0.0, 2.9, -0.3], [5.0, -7.5, 300.25]] {
            let mut w = W::new();
            lp_vec3(&mut w, v);
            w.bool(true);
            let mut r = crate::java::codec::R::new(&w.0);
            let got = r.lp_vec3().unwrap();
            let m = v.iter().fold(0.0f64, |a, b| a.max(b.abs())).ceil().max(1.0);
            for k in 0..3 {
                assert!((got[k] as f64 - v[k]).abs() <= m / 16000.0, "{v:?} → {got:?}");
            }
            assert!(r.bool().unwrap() && r.remaining() == 0);
        }
    }

    /// 2009 の読み替え（数は BDS・KDS が送る形）
    #[test]
    fn generic_particles() {
        let item = |id: i16| (id == 571).then_some(1000u32);
        assert_eq!(generic_particle(571 << 16 | 14, item), Some(("item", "item=1000".to_string())));
        assert_eq!(generic_particle(37421070, item), Some(("item", "item=1000".to_string())));
        assert_eq!(generic_particle(5 << 16 | 14, item), None);
        for (d, name) in [(15, "item_snowball"), (105, "item_snowball"), (16, "explosion"), (41, "happy_villager"), (3, "poof")] {
            assert_eq!(generic_particle(d, item).map(|x| x.0), Some(name));
            assert!(particle_id(name).is_some(), "{name}");
        }
        assert!(particle_id("item").is_some());
    }

    /// 中身の要る粒は、書けないなら送らない（読めないパケットは切断になる）。中身の並びは ParticleTypes の STREAM_CODEC
    #[test]
    fn particle_payloads() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let data = JavaData::load(&sh.blocks);
        let of = |name: &str, extra: &str| {
            let mut w = W::new();
            particle_data(&mut w, &data, particle_id(name).unwrap_or_else(|| panic!("{name}")), extra).then_some(w.0)
        };
        assert_eq!(of("item", "item=5"), Some(vec![5, 1, 0, 0]));
        for (name, extra) in [("item", ""), ("item", "item=0"), ("item", "item=x"), ("vibration", ""), ("trail", ""), ("geyser", ""), ("geyser_base", ""), ("geyser_poof", ""), ("geyser_plume", "")] {
            assert_eq!(of(name, extra), None, "{name} {extra}");
        }
        for (name, n) in [("fishing", 0), ("bubble", 0), ("splash", 0), ("happy_villager", 0), ("dust", 8), ("dust_color_transition", 12), ("entity_effect", 4), ("effect", 8), ("dragon_breath", 4), ("sculk_charge", 4), ("shriek", 1)] {
            assert_eq!(of(name, "").map(|b| b.len()), Some(n), "{name}");
        }
        // 統合版の粒の表に、書けない中身の行が無い
        for p in tables().parts.values() {
            let mut w = W::new();
            assert!(particle_data(&mut w, &data, p.ty, p.extra), "{}", p.name);
        }
    }

    #[test]
    fn actor_events() {
        for (b, j) in [(6, 6), (21, 18), (27, 20), (28, 21), (72, 38), (80, 2)] {
            assert_eq!(entity_event(b), Some(j));
        }
        // 攻撃・浮き・リード・数・込め終わり・大人になったは、ここでは送らない
        for b in [1, 4, 8, 11, 13, 14, 57, 60, 63, 69, 74, 76, 79] {
            assert_eq!(entity_event(b), None, "{b}");
        }
        for n in ["entity.generic.eat", "entity.generic.drink", "item.honey_bottle.drink", "entity.fox.eat"] {
            assert!(java_sound(n).is_some(), "{n}");
        }
    }

    #[test]
    fn tables_load() {
        let t = tables();
        assert_eq!(t.particle.get("dust").copied(), Some(21));
        assert!(t.ind.contains_key("levelup"));
        assert!(t.parts.contains_key("minecraft:critical_hit_emitter"));
        assert!(t.play.contains_key("random.orb"));
    }

    #[test]
    fn molang() {
        let j = r#"[{"name":"variable.color","value":{"type":"member_array","value":[{"name":".r","value":{"type":"float","value":1.0}},{"name":".g","value":{"type":"float","value":0.5}},{"name":".b","value":{"type":"float","value":0.0}}]}}]"#;
        assert_eq!(molang_color(&molang_vars(j)), Some(0xff8000));
        // BDS 1.26.66 で撮った形（末尾の改行・数の書き方・"v."）
        let j = "[{\"name\":\"variable.a\",\"value\":{\"type\":\"float\",\"value\":3.0}},{\"name\":\"v.c\",\"value\":{\"type\":\"member_array\",\"value\":[{\"name\":\".r\",\"value\":{\"type\":\"float\",\"value\":0.50}}]}}]\n";
        let v = molang_vars(j);
        assert_eq!(v, vec![("variable.a".to_string(), 3.0), ("variable.c.r".to_string(), 0.5)]);
        assert_eq!(molang_vars("[]\n"), vec![]);
        assert_eq!(super::super::custom::molang_v("variable.c.r * 2", 1.0, &v), Some(1.0));
    }
}
