//! Java の entity data（SET_ENTITY_DATA の中身）を、ゲームの状態（Session・Mob）から作る。
//!
//! - 番号は entities.tsv の metadata の名前から引く（種類ごとに番号が違うため。並びは 26.3 の jar の EntityDataAccessor の id と同じ）。
//! - 型の番号は 26.3 の jar の EntityDataSerializers（getSerializedId）。12/7 に jar から取り出して確かめた。
//! - 変わる値（名前・姿勢・炎など）は「無い」状態も毎回入れる（Java は送らなかった値を前のまま持つため）。
//! - 統合版の値 → Java の値の表（村人の職業・猫/狼/カエルの種類など）もここ。

use super::codec::{Nbt, W};
use super::data::{EntityInfo, JavaData};
use crate::game::mobs::Mob;
use crate::game::session::Session;

// EntityDataSerializers の番号（26.3）
pub const BYTE: i32 = 0;
pub const INT: i32 = 1;
pub const FLOAT: i32 = 3;
pub const COMPONENT: i32 = 5;
pub const OPT_COMPONENT: i32 = 6;
pub const ITEM: i32 = 7;
pub const BOOL: i32 = 8;
pub const ROTATIONS: i32 = 9;
pub const OPT_BLOCK_POS: i32 = 11;
pub const OPT_LIVING_REF: i32 = 13;
pub const OPT_BLOCK_STATE: i32 = 15;
pub const PARTICLE: i32 = 16;
pub const PARTICLES: i32 = 17;
pub const VILLAGER: i32 = 18;
pub const POSE: i32 = 20;
pub const DIRECTION: i32 = 12;
pub const PAINTING_VARIANT: i32 = 34;
pub const CAT_VARIANT: i32 = 21;
pub const WOLF_VARIANT: i32 = 25;
pub const FROG_VARIANT: i32 = 27;
pub const VEC3: i32 = 39;
pub const QUATERNION: i32 = 40;

// Pose（26.3 の Pose.id）
pub const STANDING: i32 = 0;
pub const FALL_FLYING: i32 = 1;
pub const SLEEPING: i32 = 2;
pub const SWIMMING: i32 = 3;
pub const SPIN_ATTACK: i32 = 4;
pub const CROUCHING: i32 = 5;

/// 粒の種類 entity_effect の番号（26.3 の BuiltInRegistries.PARTICLE_TYPE）
const PARTICLE_ENTITY_EFFECT: i32 = 28;

/// 1 つのエンティティの data の並び（終わりの 0xff は付けない）
pub struct Meta<'a> {
    info: &'a EntityInfo,
    pub w: W,
}

impl<'a> Meta<'a> {
    pub fn new(info: &'a EntityInfo) -> Self {
        Meta { info, w: W::new() }
    }
    /// 名前の項目があれば、番号・型を書いて値を書く関数を呼ぶ
    fn put(&mut self, key: &str, ty: i32, f: impl FnOnce(&mut W)) -> &mut Self {
        if let Some(i) = self.info.meta_index(key) {
            self.w.u8(i).varint(ty);
            f(&mut self.w);
        }
        self
    }
    pub fn has(&self, key: &str) -> bool {
        self.info.meta_index(key).is_some()
    }
    pub fn byte(&mut self, key: &str, v: u8) -> &mut Self {
        self.put(key, BYTE, |w| {
            w.u8(v);
        })
    }
    pub fn int(&mut self, key: &str, v: i32) -> &mut Self {
        self.put(key, INT, |w| {
            w.varint(v);
        })
    }
    pub fn float(&mut self, key: &str, v: f32) -> &mut Self {
        self.put(key, FLOAT, |w| {
            w.f32(v);
        })
    }
    pub fn boolean(&mut self, key: &str, v: bool) -> &mut Self {
        self.put(key, BOOL, |w| {
            w.bool(v);
        })
    }
    pub fn pose(&mut self, v: i32) -> &mut Self {
        self.put("pose", POSE, |w| {
            w.varint(v);
        })
    }
    pub fn text(&mut self, key: &str, t: &Nbt) -> &mut Self {
        self.put(key, COMPONENT, |w| t.write(&mut w.0))
    }
    pub fn opt_text(&mut self, key: &str, t: Option<&Nbt>) -> &mut Self {
        self.put(key, OPT_COMPONENT, |w| match t {
            Some(t) => {
                w.bool(true);
                t.write(&mut w.0);
            }
            None => {
                w.bool(false);
            }
        })
    }
    pub fn opt_block_pos(&mut self, key: &str, p: Option<[i32; 3]>) -> &mut Self {
        self.put(key, OPT_BLOCK_POS, |w| match p {
            Some(p) => {
                w.bool(true).position(p);
            }
            None => {
                w.bool(false);
            }
        })
    }
    pub fn opt_uuid(&mut self, key: &str, u: Option<[u8; 16]>) -> &mut Self {
        self.put(key, OPT_LIVING_REF, |w| match u {
            Some(u) => {
                w.bool(true).uuid(&u);
            }
            None => {
                w.bool(false);
            }
        })
    }
    /// Optional<BlockState>（varint の状態の番号。0 = 空気 = なし）
    pub fn opt_block_state(&mut self, key: &str, st: u32) -> &mut Self {
        self.put(key, OPT_BLOCK_STATE, |w| {
            w.varint(st as i32);
        })
    }
    pub fn villager(&mut self, key: &str, ty: i32, prof: i32, level: i32) -> &mut Self {
        self.put(key, VILLAGER, |w| {
            w.varint(ty).varint(prof).varint(level);
        })
    }
    pub fn registry(&mut self, key: &str, ser: i32, id: Option<u32>) -> &mut Self {
        match id {
            Some(i) => self.put(key, ser, |w| {
                w.varint(i as i32);
            }),
            None => self,
        }
    }
    /// 効果の粒（色つきの entity_effect を 1 つ。0 = なし）
    pub fn effect_particles(&mut self, argb: i32, ambient: bool) -> &mut Self {
        self.put("effect_particles", PARTICLES, |w| {
            if argb == 0 {
                w.varint(0);
            } else {
                w.varint(1).varint(PARTICLE_ENTITY_EFFECT).i32(argb);
            }
        });
        self.boolean("effect_ambience", ambient)
    }
    pub fn rotations(&mut self, key: &str, r: [f32; 3]) -> &mut Self {
        self.put(key, ROTATIONS, |w| {
            w.f32(r[0]).f32(r[1]).f32(r[2]);
        })
    }
    pub fn vec3(&mut self, key: &str, v: [f32; 3]) -> &mut Self {
        self.put(key, VEC3, |w| {
            w.f32(v[0]).f32(v[1]).f32(v[2]);
        })
    }
    /// 型の番号と中身を自分で書く（ent_skin.rs の profile など）
    pub fn raw(&mut self, key: &str, ty: i32, f: impl FnOnce(&mut W)) -> &mut Self {
        self.put(key, ty, f)
    }
    /// 回転（x, y, z, w）
    pub fn quat(&mut self, key: &str, q: [f32; 4]) -> &mut Self {
        self.put(key, QUATERNION, |w| {
            w.f32(q[0]).f32(q[1]).f32(q[2]).f32(q[3]);
        })
    }
    pub fn item(&mut self, key: &str, f: impl FnOnce(&mut W)) -> &mut Self {
        self.put(key, ITEM, f)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.w.0
    }
    pub fn hash(&self) -> u64 {
        let mut h: u64 = 1469598103934665603;
        for b in &self.w.0 {
            h = (h ^ *b as u64).wrapping_mul(1099511628211);
        }
        h | 1
    }
}

// ---- 共通の印（shared_flags） ----
pub const F_FIRE: u8 = 0x01;
pub const F_CROUCH: u8 = 0x02;
pub const F_SPRINT: u8 = 0x08;
pub const F_SWIM: u8 = 0x10;
pub const F_INVISIBLE: u8 = 0x20;
pub const F_GLIDE: u8 = 0x80;

/// 統合版の名札の文字 → Java の文（§ の色はそのまま。Java の文字の描き方が § を読む）。改行は空白に（1 行だけ。複数行は ents.rs が text_display で出す）
pub fn name_text(s: &str) -> Nbt {
    Nbt::Str(s.replace('\n', " "))
}

/// 人（統合版・Java のほかの人）の見た目
pub fn player(m: &mut Meta, o: &Session) {
    let pm = o.body.meta();
    let f = pm.extra_flags;
    let bit = |b: u32| f & (1i64 << b) != 0;
    let sleeping = pm.bed.filter(|_| !o.dead);
    let gliding = bit(32);
    let swimming = bit(57);
    let spin = bit(56);
    let crouch = bit(1);
    let mut fl = 0u8;
    if bit(0) {
        fl |= F_FIRE;
    }
    if crouch {
        fl |= F_CROUCH;
    }
    if bit(3) {
        fl |= F_SPRINT;
    }
    if swimming {
        fl |= F_SWIM;
    }
    if bit(5) {
        fl |= F_INVISIBLE;
    }
    if gliding {
        fl |= F_GLIDE;
    }
    let pose = if o.dead {
        STANDING
    } else if sleeping.is_some() {
        SLEEPING
    } else if gliding {
        FALL_FLYING
    } else if spin {
        SPIN_ATTACK
    } else if swimming {
        SWIMMING
    } else if crouch {
        CROUCHING
    } else {
        STANDING
    };
    // living_entity_flags: 1 = 手を使っている・2 = 左手・4 = 激流で回る
    let mut lf = 0u8;
    if bit(4) {
        lf |= 0x01;
    }
    if o.body.blocking {
        // 盾は左手に持つことが多い（右手の盾でも構える絵は出る）
        lf |= 0x03;
    }
    if spin {
        lf |= 0x04;
    }
    m.byte("shared_flags", fl).pose(pose).byte("living_entity_flags", lf);
    m.effect_particles(pm.effect_colour, pm.effect_ambient);
    m.opt_block_pos("sleeping_pos", sleeping);
    // 肌の重ね（帽子・上着など）。Java の人はその人の設定、統合版の人は 0x7f（全部）。
    // 送らないと Java は 0 とみなし、外側の層が出ない
    m.byte("player_mode_customisation", o.skin_parts);
}

/// 統合版の村人の職業（villager.rs の番号）→ Java の villager_profession の番号（26.3）
fn profession(v: i32) -> i32 {
    match v {
        1 => 5,   // farmer
        2 => 6,   // fisherman
        3 => 12,  // shepherd
        4 => 7,   // fletcher
        5 => 9,   // librarian
        6 => 3,   // cartographer
        7 => 4,   // cleric
        8 => 1,   // armorer
        9 => 14,  // weaponsmith
        10 => 13, // toolsmith
        11 => 2,  // butcher
        12 => 8,  // leatherworker
        13 => 10, // mason
        14 => 11, // nitwit
        _ => 0,   // none
    }
}

/// 統合版の村人の種類（MarkVariant: 0 平原・1 砂漠・2 ジャングル・3 サバンナ・4 雪・5 沼・6 タイガ）→ Java の villager_type の番号
fn villager_type(mark: i32) -> i32 {
    match mark {
        1 => 0,
        2 => 1,
        3 => 3,
        4 => 4,
        5 => 5,
        6 => 6,
        _ => 2,
    }
}

/// 猫（統合版 0 white・1 tuxedo・2 red・3 siamese・4 british・5 calico・6 persian・7 ragdoll・8 tabby・9 all_black・10 jellie）
fn cat_key(v: i32) -> &'static str {
    ["minecraft:white", "minecraft:black", "minecraft:red", "minecraft:siamese", "minecraft:british_shorthair", "minecraft:calico", "minecraft:persian", "minecraft:ragdoll", "minecraft:tabby", "minecraft:all_black", "minecraft:jellie"].get(v as usize).copied().unwrap_or("minecraft:tabby")
}

/// 狼（統合版 0 pale・1 ashen・2 black・3 chestnut・4 rusty・5 snowy・6 spotted・7 striped・8 woods）
fn wolf_key(v: i32) -> &'static str {
    ["minecraft:pale", "minecraft:ashen", "minecraft:black", "minecraft:chestnut", "minecraft:rusty", "minecraft:snowy", "minecraft:spotted", "minecraft:striped", "minecraft:woods"].get(v as usize).copied().unwrap_or("minecraft:pale")
}

/// カエル（統合版 0 temperate・1 cold・2 warm）
fn frog_key(v: i32) -> &'static str {
    ["minecraft:temperate", "minecraft:cold", "minecraft:warm"].get(v as usize).copied().unwrap_or("minecraft:temperate")
}

/// ウーパールーパー（統合版 0 lucy・1 cyan・2 gold・3 wild・4 blue → Java 0 lucy・1 wild・2 gold・3 cyan・4 blue）
fn axolotl(v: i32) -> i32 {
    match v {
        1 => 3,
        3 => 1,
        x => x.clamp(0, 4),
    }
}

/// 防具立ての姿勢（統合版の PoseIndex → Java の頭・胴・左腕・右腕・左脚・右脚の角度）。
/// 統合版の poses を見て近いものを選んだ（推測。0 = 既定）
fn stand_pose(i: i32) -> [[f32; 3]; 6] {
    let d = [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [-10.0, 0.0, -10.0], [-15.0, 0.0, 10.0], [-1.0, 0.0, -1.0], [1.0, 0.0, 1.0]];
    match i {
        1 => [[0.0; 3]; 6],
        2 => [[15.0, 0.0, 0.0], [0.0; 3], [-30.0, 15.0, 15.0], [-60.0, -20.0, -10.0], [-1.0, 0.0, -1.0], [1.0, 0.0, 1.0]],
        3 => [[-5.0, 0.0, 0.0], [0.0; 3], [10.0, 0.0, -5.0], [-60.0, 20.0, -10.0], [0.0, 0.0, -10.0], [0.0, 0.0, 10.0]],
        4 => [[-15.0, 0.0, 0.0], [0.0; 3], [20.0, 0.0, -10.0], [-110.0, 50.0, 0.0], [5.0, -3.0, -3.0], [-5.0, 3.0, 3.0]],
        5 => [[-15.0, 0.0, 0.0], [0.0; 3], [-110.0, 35.0, 0.0], [-110.0, -35.0, 0.0], [5.0, -3.0, -3.0], [-5.0, 3.0, 3.0]],
        6 => [[-15.0, 0.0, 0.0], [0.0; 3], [-110.0, -35.0, 0.0], [-110.0, 35.0, 0.0], [5.0, -3.0, -3.0], [-5.0, 3.0, 3.0]],
        7 => [[0.0; 3], [0.0; 3], [10.0, 0.0, -5.0], [-70.0, -40.0, 0.0], [-1.0, 0.0, -1.0], [1.0, 0.0, 1.0]],
        8 => [[16.0, 20.0, 0.0], [0.0; 3], [4.0, 8.0, 237.0], [246.0, 0.0, 89.0], [-14.0, -18.0, -16.0], [8.0, 20.0, 4.0]],
        9 => [[-10.0, 0.0, -5.0], [0.0; 3], [-105.0, 0.0, 0.0], [-100.0, 0.0, 0.0], [7.0, 0.0, 0.0], [-46.0, 0.0, 0.0]],
        10 => [[-5.0, 18.0, 0.0], [0.0, 22.0, 0.0], [8.0, 0.0, -114.0], [0.0, 84.0, 111.0], [-111.0, 55.0, 0.0], [0.0, 23.0, -13.0]],
        11 => [[-10.0, -20.0, 0.0], [0.0, -18.0, 0.0], [0.0, 0.0, -112.0], [8.0, 90.0, 111.0], [0.0, 0.0, 13.0], [-119.0, -42.0, 0.0]],
        12 => [[-4.0, 67.0, 0.0], [0.0, 8.0, 0.0], [16.0, 32.0, -8.0], [-99.0, 63.0, 0.0], [0.0, -75.0, -8.0], [4.0, 63.0, 8.0]],
        _ => d,
    }
}

/// モブ（バニラ・アドオン）の見た目。`java` は Java の種類の名前（entities.tsv の 2 列目）、`owner` は飼い主の UUID、
/// `baby` は子供の姿、`hide` は体を透明にする（独自モデルを重ねるとき）
pub fn mob(m: &mut Meta, data: &JavaData, java: &str, mb: &Mob, owner: Option<[u8; 16]>, baby: bool, hide: bool) {
    let d = mb.def();
    let mut fl = 0u8;
    if mb.fire_ticks > 0 && !d.fire_immune {
        fl |= F_FIRE;
    }
    if hide || mb.effects.has(crate::game::effects::INVISIBILITY) {
        fl |= F_INVISIBLE;
    }
    m.byte("shared_flags", fl);
    let name = mb.name.as_deref().filter(|n| !n.is_empty() && !n.contains('\n'));
    m.opt_text("custom_name", name.map(name_text).as_ref());
    m.boolean("custom_name_visible", name.is_some());
    if mb.dead.is_none() {
        m.pose(STANDING);
    }
    let (colour, ambient) = mb.effects.colour();
    m.effect_particles(colour, ambient);
    if m.has("baby") {
        m.boolean("baby", baby);
    }
    if m.has("immune_to_zombification") {
        // Java は地上のピグリン・ホグリンを震わせる（ゾンビ化は統合版のゲームが決める）
        m.boolean("immune_to_zombification", true);
    }
    // mob_flags: 4 = 襲っている（ゾンビが腕を上げる等）
    m.byte("mob_flags", if mb.ai.target.is_some() { 0x04 } else { 0 });
    let tamed = mb.tamed;
    match java {
        "sheep" => {
            m.byte("wool", (mb.color as u8 & 0x0f) | if mb.sheared { 0x10 } else { 0 });
        }
        "villager" | "zombie_villager" => {
            let level = mb.trade.as_ref().map(|t| t.tier() + 1).unwrap_or(1).clamp(1, 5);
            m.villager("villager_data", villager_type(mb.mark), profession(mb.variant), level);
            if java == "zombie_villager" {
                m.boolean("converting", mb.convert_at > 0);
            }
        }
        "slime" | "magma_cube" => {
            m.int("size", mb.variant.clamp(1, 127));
        }
        "creeper" => {
            m.int("swell_dir", if mb.ai.fuse >= 0 { 1 } else { -1 });
            m.boolean("is_powered", mb.ai.x.lo & (1 << 9) != 0);
            m.boolean("is_ignited", mb.ai.lit);
        }
        "enderman" => {
            let st = mb.carried.map(|c| data.state_of(c)).unwrap_or(0);
            m.opt_block_state("carry_state", st);
            m.boolean("creepy", mb.ai.angry_until > mb.age);
        }
        "cat" => {
            m.byte("flags", if tamed { 0x04 } else { 0 });
            m.opt_uuid("owneruuid", owner);
            m.registry("variant", CAT_VARIANT, data.registry_index("minecraft:cat_variant", cat_key(mb.variant)));
            m.int("collar_color", mb.color.clamp(0, 15));
        }
        "wolf" => {
            m.byte("flags", if tamed { 0x04 } else { 0 });
            m.opt_uuid("owneruuid", owner);
            m.int("collar_color", mb.color.clamp(0, 15));
            m.registry("variant", WOLF_VARIANT, data.registry_index("minecraft:wolf_variant", wolf_key(mb.variant)));
        }
        "parrot" => {
            m.byte("flags", if tamed { 0x04 } else { 0 });
            m.opt_uuid("owneruuid", owner);
            m.int("variant", mb.variant.clamp(0, 4));
        }
        "horse" => {
            m.byte("flags", if tamed { 0x02 } else { 0 });
            m.int("type_variant", (mb.variant.clamp(0, 6)) | (mb.mark.clamp(0, 4) << 8));
        }
        "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" => {
            m.byte("flags", if tamed { 0x02 } else { 0 });
            if m.has("chest") {
                m.boolean("chest", mb.chested);
            }
        }
        "llama" | "trader_llama" => {
            m.byte("flags", if tamed { 0x02 } else { 0 });
            m.boolean("chest", mb.chested);
            m.int("variant", mb.variant.clamp(0, 3));
        }
        "rabbit" | "fox" | "mooshroom" => {
            m.int("type", mb.variant.max(0));
        }
        "axolotl" => {
            m.int("variant", axolotl(mb.variant));
        }
        "frog" => {
            m.registry("variant", FROG_VARIANT, data.registry_index("minecraft:frog_variant", frog_key(mb.variant)));
        }
        "experience_orb" => {
            // /summon xp_orb のモブ（量は持たない）
            m.int("value", 1);
        }
        "phantom" => {
            m.int("size", 0);
        }
        "armor_stand" => {
            let pose = mb.stand.as_ref().map(|s| s.pose).unwrap_or(0);
            // 腕あり（統合版の防具立てはいつも腕がある）
            m.byte("client_flags", 0x04);
            let r = stand_pose(pose);
            for (i, k) in ["head_pose", "body_pose", "left_arm_pose", "right_arm_pose", "left_leg_pose", "right_leg_pose"].iter().enumerate() {
                m.rotations(k, r[i]);
            }
        }
        "wither" | "guardian" | "elder_guardian" => super::boss::mob_meta(m, java, mb),
        "mannequin" => {
            // 名前の下の「NPC」を出さない
            m.opt_text("description", None);
        }
        _ => {}
    }
}

/// 統合版の絵の名前（Motif: Kebab・SkullAndRoses など）→ Java の painting_variant の名前（minecraft:kebab・minecraft:skull_and_roses）
pub fn painting_key(motif: &str) -> String {
    let mut k = String::from("minecraft:");
    for (i, c) in motif.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                k.push('_');
            }
            k.push(c.to_ascii_lowercase());
        } else {
            k.push(c);
        }
    }
    k
}

/// 絵画: 向き（Java の 3D の向き 2〜5）と絵（Holder: 設定の段階で送った painting_variant の並びの番号 + 1。0 は「その場で中身を書く」）
pub fn painting(m: &mut Meta, data: &JavaData, motif: &str, dir: i32) {
    m.put("direction", DIRECTION, |w| {
        w.varint(dir);
    });
    if let Some(i) = data.registry_index("minecraft:painting_variant", &painting_key(motif)) {
        m.put("painting_variant", PAINTING_VARIANT, |w| {
            w.varint(i as i32 + 1);
        });
    }
}

/// 経験値のオーブ
pub fn orb(m: &mut Meta, value: i32) {
    m.int("value", value.max(1));
}

/// 頭の上の文字（text_display）。billboard は center（3）・背景は既定の半透明
pub fn label(m: &mut Meta, text: &str) {
    m.text("text", &Nbt::Str(text.to_string()));
    m.byte("billboard_render_constraints", 3);
    m.vec3("translation", [0.0, 0.2, 0.0]);
}

/// 独自モデルの見た目（item_display）。大きさは scale、向きは体に合わせる
/// model = 独自の形（item_display の fixed・足元が形の中心）。そうでなければ物の形（none・中心を高さの半分へ上げる）
pub fn visual(m: &mut Meta, scale: f32, model: bool, f: impl FnOnce(&mut W)) {
    m.vec3("scale", [scale, scale, scale]);
    m.vec3("translation", [0.0, if model { 0.0 } else { scale / 2.0 }, 0.0]);
    m.int("pos_rot_interpolation_duration", 3);
    m.item("item_stack", f);
    // item_display（26.3 の ItemDisplayContext）: 0 = none・8 = fixed
    m.byte("item_display", if model { 8 } else { 0 });
}

/// 触れる箱（interaction）。幅・高さ・叩いたら返事
pub fn hitbox(m: &mut Meta, w: f32, h: f32) {
    m.float("width", w.max(0.2)).float("height", h.max(0.2)).boolean("response", true);
}

/// 残留ポーションの雲（area_effect_cloud）: 半径（0.1 ごとに丸めて送り直しを減らす）・粒（色つきの entity_effect か dragon_breath）
pub fn cloud(m: &mut Meta, radius: f32, argb: i32, dragon: bool) {
    m.float("radius", (radius * 10.0).round() / 10.0);
    m.boolean("waiting", false);
    let breath = if dragon { super::fx::particle_id("dragon_breath") } else { None };
    m.put("particle", PARTICLE, |w| match breath {
        Some(id) => {
            w.varint(id as i32).f32(1.0);
        }
        None => {
            w.varint(PARTICLE_ENTITY_EFFECT).i32(if argb == 0 { -1 } else { argb | 0xff00_0000u32 as i32 });
        }
    });
}
