//! Java 版の人に見せるモブの姿（座る・眠る・怒る・丸まる・掘る・頬をふくらませるなど）。
//!
//! 統合版は「印」（EntityDataFlag）と property で姿を決め、Java は種類ごとの項目と pose で決める。ここで、KDS が統合版の人へ
//! 送っている印（Mob::looks）から読み替える。動きの側に Java だけの分は要らない。
//! 項目の名前・型・ビット・番号は 26.3 の server.jar を javap で読んで確かめた（各クラスの defineSynchedData・FLAG_…・
//! handleEntityEvent・Pose・ArmadilloState・Sniffer.State・CopperGolemState）。
//! 12/25 までは懐いた印のほかは何も送っていなくて、Java の人にはどのモブも、座っても眠っても同じ姿に見えていた。

use super::data::JavaData;
use super::meta::{Meta, SLEEPING, STANDING};
use crate::game::mobs::Mob;

// 統合版の印の番号
const USING_ITEM: u32 = 4;
const CLIMBING: u32 = 18;
const RESTING: u32 = 23;
const SITTING: u32 = 24;
const ANGRY: u32 = 25;
const INTERESTED: u32 = 26;
const CHARGED: u32 = 27;
const TAMED: u32 = 28;
const SHEARED: u32 = 31;
const MOVING: u32 = 34;
const STANDING_UP: u32 = 39;
const SHAKING: u32 = 40;
const SHOW_BOTTOM: u32 = 38;
const CHARGING: u32 = 43;
const DANCING: u32 = 51;
const LAYING_EGG: u32 = 60;
const EATING: u32 = 63;
const LYING: u32 = 64;
const SNEEZING: u32 = 65;
const ROLLING: u32 = 67;
const ASLEEP: u32 = 76;
const ROARING: u32 = 84;
const AIMING: u32 = 88;
const STALKING: u32 = 91;
const CELEBRATING: u32 = 93;
const RAMMING: u32 = 97;
const PLAYING_DEAD: u32 = 98;
const CROAKING: u32 = 101;
const EAT_MOB: u32 = 102;
const JUMP_GOAL: u32 = 103;
const EMERGING: u32 = 104;
const SNIFFING: u32 = 105;
const DIGGING: u32 = 106;
const SONIC_BOOM: u32 = 107;
const SCENTING: u32 = 110;
const RISING: u32 = 111;
const HAPPY: u32 = 112;
const SEARCHING: u32 = 113;

// EntityDataSerializers の番号（26.3。meta.rs に無い分）
const LONG: i32 = 2;
const DIRECTION: i32 = 12;
const ZOMBIE_NAUTILUS_VARIANT: i32 = 32;
const SNIFFER_STATE: i32 = 35;
const ARMADILLO_STATE: i32 = 36;
const GOLEM_STATE: i32 = 37;
const COPPER_STATE: i32 = 38;

/// 立っている印（0〜63・64〜127）
#[derive(Clone, Copy)]
pub struct Looks([i64; 2]);

impl Looks {
    pub fn of(m: &Mob) -> Self {
        Looks(m.looks())
    }
    pub fn on(self, bit: u32) -> bool {
        self.0[(bit >> 6) as usize] >> (bit & 63) & 1 != 0
    }
    /// 初めに立っている印の番号
    fn first(self, of: &[(u32, i32)]) -> Option<i32> {
        of.iter().find(|x| self.on(x.0)).map(|x| x.1)
    }
}

/// 眠っている村人のベッド（枕の側のマス）。Java は体をこのマスの真ん中に置き、足の側へずらすのは見る人の側
/// （LivingEntity.setPosToBed・LivingEntityRenderer）
pub fn bed(m: &Mob) -> Option<[i32; 3]> {
    m.vl.as_ref().filter(|v| v.sleeping).and_then(|v| v.slept_in).map(|b| b.0)
}

/// Pose の番号（26.3）
fn pose(java: &str, l: Looks, on_ground: bool) -> i32 {
    match java {
        "warden" => l.first(&[(EMERGING, 13), (DIGGING, 14), (ROARING, 11), (SNIFFING, 12)]),
        // 構える（SHOOTING）・息を吸う（INHALING）→ 跳ぶ（LONG_JUMPING）・すべって動く（SLIDING）
        "breeze" => l.first(&[(AIMING, 16), (JUMP_GOAL, if on_ground { 17 } else { 6 }), (MOVING, 15)]),
        "frog" => l.first(&[(JUMP_GOAL, 6), (EAT_MOB, 9), (CROAKING, 8)]),
        "camel" | "camel_husk" => l.first(&[(SITTING, 10)]),
        _ => None,
    }
    .unwrap_or(STANDING)
}

/// 項目「flags」（1 バイト）のうち、印で決まる分。None = その項目を持たない種類
fn flags(java: &str, l: Looks) -> Option<u8> {
    let of: &[(u32, u8)] = match java {
        "wolf" | "cat" | "parrot" | "nautilus" | "zombie_nautilus" => &[(SITTING, 0x01), (TAMED, 0x04)],
        "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" | "camel_husk" | "llama" | "trader_llama" => &[(TAMED, 0x02), (EATING, 0x10), (STANDING_UP, 0x20)],
        "fox" => &[(SITTING, 0x01), (STALKING, 0x04), (INTERESTED, 0x08), (ASLEEP, 0x20)],
        "panda" => &[(SNEEZING, 0x02), (ROLLING, 0x04), (SITTING, 0x08), (LYING, 0x10)],
        "bat" => &[(RESTING, 0x01)],
        "blaze" => &[(CHARGED, 0x01)],
        "vex" => &[(CHARGING, 0x01)],
        "spider" | "cave_spider" => &[(CLIMBING, 0x01)],
        "bee" | "iron_golem" => &[],
        _ => return None,
    };
    Some(of.iter().filter(|x| l.on(x.0)).fold(0, |a, x| a | x.1))
}

/// 襲う構え（mob_flags の 4）: ゾンビが腕を上げる・スケルトンが弓を引く・ヴィンディケーターが斧を出す。相手がモブ（x.prey）でも同じ
fn aggressive(m: &Mob, l: Looks) -> bool {
    m.ai.target.is_some() || m.ai.x.prey.is_some() || l.on(ANGRY) || l.on(AIMING)
}

/// 姿勢・印・種類ごとの項目（meta::mob から。名前・色・種類違いは meta.rs）
pub fn put(m: &mut Meta, data: &JavaData, java: &str, mb: &Mob) {
    let l = Looks::of(mb);
    let vanilla = mb.def().custom.is_none();
    let x = &mb.ai.x;
    if mb.dead.is_none() {
        let bed = bed(mb);
        if mb.vl.is_some() {
            m.opt_block_pos("sleeping_pos", bed);
        }
        m.pose(if bed.is_some() { SLEEPING } else { pose(java, l, mb.on_ground) });
        // 体力で見た目が変わる: 鉄のゴーレムのひび・オオカミの尾（Java の最大に合わせる。最大は送っていないので種類の既定）
        if let Some(max) = [("iron_golem", 100.0), ("wolf", 8.0)].iter().find(|x| x.0 == java).map(|x| x.1) {
            m.float("health", (mb.health / mb.max_hp().max(1.0)).clamp(0.01, 1.0) * max);
        }
    }
    m.byte("mob_flags", if aggressive(mb, l) { 0x04 } else { 0 });
    if let Some(f) = flags(java, l) {
        let more = match java {
            // 刺したあと・蜜を持っている
            "bee" => ((x.st == 9) as u8) << 2 | ((x.prop != 0) as u8) << 3,
            "iron_golem" => mb.player_made as u8,
            _ => 0,
        };
        m.byte("flags", f | more);
    }
    // 怒り（この時刻まで）。見る人の時刻と比べるだけなので、怒っている間は大きい値でよい（NeutralMob.isAngry）
    if m.has("anger_end_time") {
        let mad = l.on(ANGRY) || mb.ai.target.is_some();
        m.raw("anger_end_time", LONG, |w| {
            w.varlong(if mad { i64::MAX } else { -1 });
        });
    }
    // ピグリン・ホグリン: Java は地上で震わせるので、ふだんは「ゾンビ化しない」。統合版で震えている間だけ震わせる
    m.boolean("immune_to_zombification", !l.on(SHAKING));
    // ピリジャー・ピグリンがクロスボウを引いている
    m.boolean("is_charging_crossbow", mb.ai.xb > 0 && !mb.ai.xb_loaded);
    m.boolean("is_celebrating", l.on(CELEBRATING));
    variants(m, data, java, mb);
    // エンドクリスタルの台（置いた物には無い）と、ドラゴンを呼び直す時の光線（ドラゴンを治す光線は、見る人の側が自分で描く）
    m.boolean("show_bottom", l.on(SHOW_BOTTOM));
    m.opt_block_pos("beam_target", mb.beam.filter(|_| mb.no_base));
    match java {
        "wolf" => {
            m.boolean("interested", l.on(INTERESTED));
        }
        "cat" => {
            m.boolean("is_lying", l.on(ASLEEP));
        }
        "polar_bear" => {
            m.boolean("standing", l.on(STANDING_UP));
        }
        "strider" => {
            m.boolean("suffocating", l.on(SHAKING));
        }
        "ghast" => {
            m.boolean("is_charging", l.on(CHARGED));
        }
        "allay" => {
            m.boolean("dancing", l.on(DANCING));
        }
        "piglin" => {
            m.boolean("is_dancing", l.on(DANCING));
        }
        "axolotl" => {
            m.boolean("playing_dead", l.on(PLAYING_DEAD));
        }
        "witch" => {
            m.boolean("using_item", l.on(USING_ITEM));
        }
        "evoker" => {
            m.byte("spell_casting", crate::game::mobs::evoker::java_spell(mb));
        }
        "zombie" | "husk" | "zombified_piglin" => {
            m.boolean("drowned_conversion", l.on(SHAKING));
        }
        "skeleton" => {
            m.boolean("stray_conversion", l.on(SHAKING));
        }
        "bogged" => {
            m.boolean("sheared", l.on(SHEARED));
        }
        "snow_golem" => {
            m.byte("pumpkin", if l.on(SHEARED) { 0 } else { 0x10 });
        }
        "turtle" => {
            m.boolean("has_egg", vanilla && x.flag).boolean("laying_egg", l.on(LAYING_EGG));
        }
        "camel" | "camel_husk" => {
            // 負 = 座っている（姿勢を変えた時刻。0・−1 なら、変わる途中の動きなしで切り替わる）
            m.raw("last_pose_change_tick", LONG, |w| {
                w.varlong(if l.on(SITTING) { -1 } else { 0 });
            });
        }
        "warden" => {
            // 心音の間（Java は見る人の側で鳴らす。150 以上でいちばん速い）
            m.int("client_anger_level", x.anger.iter().map(|a| a.1).max().unwrap_or(0).clamp(0, 150));
        }
        "sniffer" => {
            let st = l.first(&[(DIGGING, 5), (RISING, 6), (SEARCHING, 4), (SCENTING, 2), (SNIFFING, 3), (HAPPY, 1)]).unwrap_or(0);
            m.raw("state", SNIFFER_STATE, |w| {
                w.varint(st);
            });
        }
        "armadillo" => {
            // 統合版 0 ほどけた・1 丸まった・2 のぞく・3 ゆるめる・4 ほどける → Java 0 ふつう・2 丸まった・3 ほどける
            let st = [0, 2, 2, 2, 3][x.prop.clamp(0, 4) as usize];
            m.raw("armadillo_state", ARMADILLO_STATE, |w| {
                w.varint(st);
            });
        }
        "panda" => {
            // 種類は「親ゆずりの 2 つ」がそろっていれば、どれもそのまま出る（Panda.Gene）
            let g = mb.variant.clamp(0, 6) as u8;
            m.byte("main_gene", g).byte("hidden_gene", g);
            m.int("eat_counter", l.on(EATING) as i32);
        }
        "creaking" => {
            // 0 眠っている・1 見られて止まっている・2 動く・3〜 崩れる
            m.boolean("can_move", matches!(x.prop, 0 | 2)).boolean("is_active", x.prop != 0).boolean("is_tearing_down", x.prop > 2);
            m.opt_block_pos("home_pos", x.home);
        }
        "copper_golem" => {
            let (rust, does) = (x.props2[0].clamp(0, 3), (x.t2 as i32).clamp(0, 4));
            m.raw("weather_state", COPPER_STATE, |w| {
                w.varint(rust);
            });
            // 0 なし・1 取った・2 取れない・3 入れた・4 入らない（統合版の chest_interaction と同じ並び）
            m.raw("copper_golem_state", GOLEM_STATE, |w| {
                w.varint(does);
            });
        }
        "zombie_nautilus" => {
            let key = if x.prop == 1 { "minecraft:warm" } else { "minecraft:temperate" };
            m.registry("variant", ZOMBIE_NAUTILUS_VARIANT, data.registry_index("minecraft:zombie_nautilus_variant", key));
        }
        "shulker" if vanilla => {
            // 統合版の色は黒 0〜白 15（Java と逆）・16 は染めていない
            let c = if (0..16).contains(&mb.variant) { 15 - mb.variant } else { 16 };
            let face = x.shk.face.min(5) as i32;
            m.raw("attach_face", DIRECTION, |w| {
                w.varint(face);
            });
            m.byte("peek", x.shk.peek).byte("color", c as u8);
        }
        "tropical_fish" if vanilla => {
            m.int("type_variant", fish(mb.variant, mb.mark, mb.color, mb.color2));
        }
        "salmon" if vanilla => {
            // 0 小・1 中・2 大
            m.int("type", if mb.size_k < 0.9 { 0 } else if mb.size_k > 1.1 { 2 } else { 1 });
        }
        "sulfur_cube" if vanilla => {
            m.int("size", mb.variant.clamp(1, 2));
        }
        "pufferfish" if vanilla => {
            m.int("puff_state", mb.variant.clamp(0, 2));
        }
        _ => {}
    }
}

/// 熱帯魚の型（TropicalFish.packVariant: 形 0〜1・模様 0〜5 <<8・体の色 <<16・模様の色 <<24）。統合版は Variant・MarkVariant・Color・Color2
fn fish(shape: i32, pattern: i32, body: i32, mark: i32) -> i32 {
    shape.clamp(0, 1) | pattern.clamp(0, 5) << 8 | (body & 15) << 16 | (mark & 15) << 24
}

/// 声の種類（Java の音の名前に入る語: entity.cow_moody.ambient の moody）。"" = ふつう。統合版の sound_variant から
/// （オオカミの mad は、Java では angry）
pub fn voice(java: &str, mb: &Mob) -> &'static str {
    let n = mb.ai.x.prop.max(0) as usize;
    match java {
        "wolf" => ["", "big", "cute", "grumpy", "angry", "puglin", "sad"].get(n).copied().unwrap_or(""),
        "cat" => ["", "royal"].get(n).copied().unwrap_or(""),
        "cow" | "pig" | "chicken" => crate::game::mobs::farm::java_keys(mb).map_or("", |k| if k.1 == "classic" { "" } else { k.1 }),
        _ => "",
    }
}

/// 声の種類（minecraft:wolf_sound_variant など）と、土地の姿（minecraft:cow_variant など）の項目。傷ついた時と倒れた時の声は、
/// 見る人の側がこの項目で選ぶ
fn variants(m: &mut Meta, data: &JavaData, java: &str, mb: &Mob) {
    let sound = match java {
        "cat" => 22,
        "cow" => 24,
        "wolf" => 26,
        "pig" => 29,
        "chicken" => 31,
        _ => return,
    };
    let v = voice(java, mb);
    let key = format!("minecraft:{}", if v.is_empty() { "classic" } else { v });
    m.registry("sound_variant", sound, data.registry_index(&format!("minecraft:{java}_sound_variant"), &key));
    // 牛・豚・ニワトリの姿は、型の番号が声の 1 つ前
    if let Some((look, _)) = crate::game::mobs::farm::java_keys(mb) {
        m.registry("variant", sound - 1, data.registry_index(&format!("minecraft:{java}_variant"), &format!("minecraft:{look}")));
    }
}

/// 1 回だけ送る出来事（ENTITY_EVENT）で始まる動きの印（events の並び）
pub fn cues(java: &str, mb: &Mob) -> u8 {
    match java {
        "warden" => Looks::of(mb).on(SONIC_BOOM) as u8,
        "wolf" => (Looks::of(mb).on(SHAKING) as u8) << 1,
        // 跳ねるたびに
        "rabbit" => ((!mb.on_ground && mb.vel[1] > 0.1) as u8) << 2,
        "goat" => (Looks::of(mb).on(RAMMING) as u8) << 3,
        "armadillo" => ((mb.ai.x.prop == 2) as u8) << 4,
        "creaking" => ((mb.ai.x.props2[0] > 0) as u8) << 5,
        _ => 0,
    }
}

/// cues が変わった時に送る ENTITY_EVENT の番号: ウォーデンの溜め 62・オオカミの水切り 8（やめる 56）・ウサギが跳ぶ 1・
/// ヤギが頭を下げる 58（戻す 59）・アルマジロがのぞく 64・クリーキングが揺れる 66
pub fn events(was: u8, now: u8) -> impl Iterator<Item = u8> {
    const UP: [u8; 6] = [62, 8, 1, 58, 64, 66];
    const DOWN: [u8; 6] = [0, 56, 0, 59, 0, 0];
    (0..6).filter_map(move |i| match (was >> i & 1, now >> i & 1) {
        (0, 1) => Some(UP[i]),
        (1, 0) => Some(DOWN[i]),
        _ => None,
    }).filter(|e| *e != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(bits: &[u32]) -> Looks {
        let mut v = [0i64; 2];
        for b in bits {
            v[(b >> 6) as usize] |= 1i64 << (b & 63);
        }
        Looks(v)
    }

    #[test]
    fn flags_and_poses() {
        assert_eq!(flags("wolf", with(&[SITTING, TAMED])), Some(5));
        assert_eq!(flags("fox", with(&[ASLEEP])), Some(0x20));
        assert_eq!(flags("horse", with(&[TAMED])), Some(2));
        assert_eq!(flags("pig", with(&[SITTING])), None);
        assert!(with(&[EATING]).on(63) && !with(&[EATING]).on(127));
        assert_eq!(pose("warden", with(&[ROARING]), true), 11);
        assert_eq!(pose("breeze", with(&[JUMP_GOAL]), true), 17);
        assert_eq!(pose("breeze", with(&[JUMP_GOAL]), false), 6);
        assert_eq!(pose("cow", with(&[SITTING]), true), STANDING);
    }

    #[test]
    fn fish_packs_like_java() {
        // kob・白・白 = 0（Java の既定）、clayfish（大きい形の 5 番）・橙・黒
        assert_eq!(fish(0, 0, 0, 0), 0);
        assert_eq!(fish(1, 5, 1, 15), 1 | 5 << 8 | 1 << 16 | 15 << 24);
    }

    #[test]
    fn events_fire_once() {
        assert_eq!(events(0, 1).collect::<Vec<_>>(), [62]);
        assert_eq!(events(1, 1).count(), 0);
        assert_eq!(events(1, 0).count(), 0);
        assert_eq!(events(0b1010, 0b0100).collect::<Vec<_>>(), [56, 1, 59]);
    }
}
