//! 防具立て（minecraft:armor_stand）。BDS と同じにする:
//! - 置く: 防具立てのアイテムでブロックをクリック → 置いた人の方を向いて（45 度刻み）立つ。考えない・歩かない・押されない。落ちるだけ（落下ダメージなし）。
//! - 触る: 防具・頭は合う場所へ、ほかの物は手へ（あった物と入れ替え）。手が空なら、触った高さの場所の物を取る。しゃがんで触ると姿勢（0〜12）が変わる。
//! - 壊す（BDS 1.26.66 のパケットを撮って合わせた。tools/gt-join/standcap.go）:
//!   - サバイバルの人が殴る: 1 回目は揺れるだけ（LevelEvent 1061・HurtTime 9→0 を毎 tick・HurtDirection は殴るたびに逆）。
//!     揺れている間（約 0.45 秒）にもう 1 回で壊れる（1061・破片 2017・壊れた音 1060 → 防具立てのアイテムと着ていた物）。
//!     ActorEvent（赤くなる・倒れる）もノックバックも出さない。
//!   - クリエイティブの人が殴る: 1 回で壊れ（2017・1060）、何も落とさない（着ていた物も）。
//!   - 人が撃った矢・トライデント: その人が殴ったのと同じ（サバイバルは揺れる・クリエイティブはすぐ壊れる）。
//!     撃った人のいない矢（ディスペンサーなど）: 1 本ですぐ壊れる（1061 なし）。矢は消えて bow.hit の音。雪玉などは何も起きない。
//!   - 爆発・/kill: 着ていた物だけ落として消える（防具立てのアイテム・音・破片なし）。奈落: 何も落とさず消える。
//!   - 火・溶岩に触れている間は 10 tick ごとに 0.05、燃えている間は 20 tick ごとに 1（どちらも着ている防具で減る。singe）。
//!     焚き火は約 5 秒で壊れる（prick）。サボテンは効かない。雷は傷なしで 8 秒燃える。毒・衰弱・即時ダメージ・ウィザーローズは体力がそのまま減る。
//!     体力がほぼ 0（GONE 以下）になったら壊れる（struck_by）。
//!     落下: 音（1062）だけ。落ちてきた金床・ブロック、スクリプトの applyDamage（fire・fireTick と爆発のほか）は効かない。
//!     どれで壊れても、着ていた物・持っていた物だけを落とす（12/24 bp/KaroAs1・KaroAs2）。
//! - 保存: BDS と同じ名前（Armor・Mainhand・Offhand・Pose.PoseIndex）。

use super::{send_to, Mob};
use crate::game::entities::Entities;
use crate::game::inventory::{write_instance, Inv};
use crate::game::items::{ItemInfo, Rng, Stack, Tables};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::{self as pk, packet};
use std::collections::HashMap;

/// 姿勢の数（BDS の PoseIndex 0〜12）
pub const POSES: i32 = 13;
/// 殴られたときの揺れの長さ（HurtTime。BDS は 10 を入れてその tick のうちに 1 減らすので、送るのは 9 から）
const HURT_TIME: i32 = 9;

/// 体力が 0 になったときの壊れ方（on_death が見る）
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Death {
    /// 爆発・/kill など: 着ていた物だけ落とす。音・破片なし
    #[default]
    Kill,
    /// 殴って・撃って壊した: 破片と音、防具立てのアイテムと着ていた物を落とす
    Broke,
    /// クリエイティブの人が壊した: 破片と音だけ。何も落とさない
    Creative,
    /// 奈落: 何も出さずに消える
    Silent,
}

#[derive(Clone, Debug)]
pub struct Stand {
    /// 頭・胴・脚・足
    pub armor: [Option<Stack>; 4],
    /// 左手（/replaceitem entity … slot.weapon.offhand で持たせる。触っても取れない。BDS と同じ）
    pub offhand: Option<Stack>,
    /// 姿勢（メタデータ 79 = PoseIndex）
    pub pose: i32,
    /// 揺れの残り（メタデータ 11 = HurtTime）。0 より大きい間にもう一度殴られると壊れる
    pub hurt_time: i32,
    /// 揺れの向き（メタデータ 12 = HurtDirection）。殴られるたびに逆へ。初めは 1
    pub hurt_dir: i32,
    /// 一度でも揺れた（メタデータ 1 = StructuralIntegrity が 1 から -10 になる。BDS と同じ）
    pub shaken: bool,
    pub death: Death,
    /// 焚き火・サボテンの次の傷が小さい方（0.05）か（prick）
    light: bool,
}

impl Default for Stand {
    fn default() -> Self {
        Stand { armor: Default::default(), offhand: None, pose: 0, hurt_time: 0, hurt_dir: 1, shaken: false, death: Death::Kill, light: false }
    }
}

/// メタデータに足す分（1 = StructuralIntegrity・11 = HurtTime・12 = HurtDirection・79 = PoseIndex）の数
pub const META_KEYS: u32 = 4;

/// メタデータの防具立ての分を書く（mobs::write_meta から）
pub fn write_meta(st: &Stand, w: &mut crate::proto::io::Writer) {
    w.varu32(1).varu32(2).u8(2);
    w.vari32(if st.shaken { -10 } else { 1 });
    w.varu32(11).varu32(2).u8(2);
    w.vari32(st.hurt_time);
    w.varu32(12).varu32(2).u8(2);
    w.vari32(st.hurt_dir);
    w.varu32(79).varu32(2).u8(2);
    w.vari32(st.pose);
}

/// SetActorData で変わった所だけ送る（BDS と同じ。int の組）
fn meta_ints(rid: u64, kv: &[(u32, i32)]) -> Vec<u8> {
    packet(39, |w| {
        w.varu64(rid);
        w.varu32(kv.len() as u32);
        for &(k, v) in kv {
            w.varu32(k).varu32(2).u8(2);
            w.vari32(v);
        }
        w.varu32(0).varu32(0); // properties なし
        w.varu64(0);
    })
}

/// 毎 tick（mobs::tick から）: 揺れを 1 減らして送る（BDS は 9→0 を毎 tick 送る）
pub fn tick(m: &mut Mob, out: &mut Outbox) {
    let Some(st) = m.stand.as_mut() else { return };
    if st.hurt_time > 0 {
        st.hurt_time -= 1;
        let p = meta_ints(m.rid, &[(11, st.hurt_time)]);
        send_to(out, &m.viewers, &p);
    }
}

/// 揺れている（遠くても毎 tick 進める）
pub fn shaking(m: &Mob) -> bool {
    m.stand.as_ref().is_some_and(|s| s.hurt_time > 0)
}

/// 人に殴られた・人の撃った物が当たった結果
#[derive(Debug, PartialEq)]
enum Struck {
    Shook,
    Broke,
    Creative,
}

/// 人に殴られた（creative = クリエイティブの人）。1 回目は揺れる、揺れている間なら壊れる。
fn struck(m: &mut Mob, creative: bool, out: &mut Outbox) -> Struck {
    if creative {
        return Struck::Creative;
    }
    let feet = m.pos;
    let rid = m.rid;
    let Some(st) = m.stand.as_mut() else { return Struck::Shook };
    send_to(out, &m.viewers, &pk::level_event(1061, feet, 0));
    if st.hurt_time > 0 {
        return Struck::Broke;
    }
    st.hurt_time = HURT_TIME;
    st.hurt_dir = -st.hurt_dir;
    let mut kv = vec![];
    if !st.shaken {
        st.shaken = true;
        kv.push((1, -10));
    }
    kv.push((11, st.hurt_time));
    kv.push((12, st.hurt_dir));
    send_to(out, &m.viewers, &meta_ints(rid, &kv));
    Struck::Shook
}

/// 飛んできた物が当たった（arrows.rs・mobs::hurt から）。shooter = 撃った人（Some(クリエイティブか)）。
/// 壊れるときは体力を 0 にして、壊れ方を覚えておく（on_death が音・破片・落とす物を出す）。
pub fn shot(m: &mut Mob, shooter: Option<bool>, out: &mut Outbox) {
    if m.dead.is_some() || m.health <= 0.0 {
        return;
    }
    // BDS 1.26.70.3: サバイバルの人の矢でも 1 本で壊れる（出来事 1060・2017 と防具立てのアイテム。12/10 shoot.py。
    // それまでは殴ったのと同じ「1 回めは揺れるだけ」にしていた）。クリエイティブの人の矢は落とさずに消す
    let death = if shooter == Some(true) { Death::Creative } else { Death::Broke };
    // 人の撃った矢は、当たった音（1061）も鳴る
    if shooter.is_some() {
        send_to(out, &m.viewers, &pk::level_event(1061, m.pos, 0));
    }
    if super::dbg() {
        eprintln!("防具立て: {} に飛んできた物が当たって壊れる（{death:?}）", m.rid);
    }
    if let Some(st) = m.stand.as_mut() {
        st.death = death;
    }
    m.health = 0.0;
}

/// 傷を受けた（mobs::hurt から。矢は arrows.rs が shot を直に呼ぶ）。返すのは受けた傷。
pub fn hurt(m: &mut Mob, dmg: f32, cause: &str, by_player: bool, out: &mut Outbox) -> f32 {
    if m.dead.is_some() || m.health <= 0.0 || dmg <= 0.0 {
        return 0.0;
    }
    let death = match cause {
        "entity_explosion" | "block_explosion" => Death::Kill,
        "void" => Death::Silent,
        "fall" => {
            send_to(out, &m.viewers, &pk::level_event(1062, m.pos, 0));
            return 0.0;
        }
        "projectile" | "entity_attack" if by_player => {
            shot(m, Some(false), out);
            return if m.health <= 0.0 { dmg } else { 0.0 };
        }
        "projectile" => {
            shot(m, None, out);
            return dmg;
        }
        // 効果とウィザーローズ: 防具で減らず、体力がそのまま減る（10 tick の無敵つき）。BDS 1.26.70.3 12/24 bp/KaroAs1: 毒は 1 まで・猛毒と衰弱と
        // ウィザーローズ（51 tick 目）は壊れる・即時ダメージは 1 回。前はどれも効かなかった。applyDamage の magic・wither は効かない（script/host/entity.rs）
        "magic" | "wither" => {
            if m.age < m.immune_until {
                return 0.0;
            }
            struck_by(m, dmg, out);
            return dmg;
        }
        // applyDamage・/damage の fire は 5 秒燃える（bp/KaroAs2: 1・21・41・61・81 tick 目に 1）
        "fire" => {
            m.fire_ticks = m.fire_ticks.max(100);
            m.meta_dirty = true;
            return dmg;
        }
        // 雷・金床・落ちてきたブロック・とげなど: 効かない（前は壊れた）
        _ => return 0.0,
    };
    if let Some(st) = m.stand.as_mut() {
        st.death = death;
    }
    m.health = 0.0;
    dmg
}

/// 防具立てが壊れる体力。BDS 1.26.70.3 12/24〜25 bp/KaroAs2・KaroAs4: 燃えて 0.82 → 0.08 になる tick に消え、火の中で 0.05・0.04 になると消える。
/// 0.09・0.1・0.4 では残る（Java の 0.5 とは違う）。境はその間を取った。前は 0 まで残り、雷に打たれた物が 0.08 で立っていた
const GONE: f32 = 0.085;

/// 体力を減らして知らせる。これで壊れたら、着ていた物だけを落とす。残りが GONE 以下になったら壊れる
fn struck_by(m: &mut Mob, dmg: f32, out: &mut Outbox) {
    if let Some(st) = m.stand.as_mut() {
        st.death = Death::Kill;
    }
    m.health -= dmg;
    if m.health <= GONE {
        m.health = 0.0;
    }
    m.immune_until = m.age + 10;
    send_to(out, &m.viewers, &pk::actor_event(m.rid, 2, -1));
}

/// 触れている火・溶岩（0.05）と、燃えている傷（1）。mod.rs から毎 tick・10 tick の無敵つき。
/// BDS 1.26.70.3 12/24 bp/KaroMc1・KaroAs1・KaroAs2: 火の中では 6 → 5.95 → 5.9 …、出たあとは 20 tick ごとに 1。鉄のヘルメットと金の
/// チェストプレートを着ていると 0.036 と 0.74（防御 7 点の割合。survival.rs の式と同じ）。前は燃えても減らなかった
pub fn singe(m: &mut Mob, dmg: f32, t: &Tables, out: &mut Outbox) {
    if m.dead.is_some() || m.health <= 0.0 || m.age < m.immune_until {
        return;
    }
    let Some(st) = m.stand.as_ref() else { return };
    let pts = st.armor.iter().flatten().filter_map(|a| t.info(a.id)).map(|i| i.defence).sum::<f32>().min(20.0);
    let tough: f32 = st.armor.iter().flatten().map(|a| crate::game::survival::toughness(t.name(a.id))).sum();
    let cut = 0.04 * (pts * 0.2).max(pts - dmg / (2.0 + tough / 4.0));
    struck_by(m, dmg * (1.0 - cut.max(0.0)), out);
}

/// スクリプトの applyDamage の fireTick: 燃えている傷（1）を 1 回受けるだけで、燃え続けない。BDS 1.26.70.3 12/24〜25 bp/KaroAs2・KaroAs4: 0.5・1・
/// 3・10 のどれを渡しても 1（防具で減る）で、そのあと減らない。同じ tick の 2 回目は減らないが、返り値は true。前は効かなかった
pub fn fire_tick(m: &mut Mob, t: &Tables, out: &mut Outbox) -> bool {
    let ok = m.dead.is_none() && m.health > 0.0;
    singe(m, 1.0, t, out);
    ok
}

/// 焚き火に触れている（mod.rs から毎 tick）: 10 tick ごとに 1 と 0.05 を交互に受け、101 tick 目に壊れる
/// （BDS 1.26.70.3 12/24 bp/KaroMc1・KaroSt1: 5 → 4.95 → 3.95 → 3.9 …。前は残った）
pub fn prick(m: &mut Mob, t: &Tables, out: &mut Outbox) {
    if m.dead.is_some() || m.health <= 0.0 || m.age < m.immune_until {
        return;
    }
    let Some(st) = m.stand.as_mut() else { return };
    st.light = !st.light;
    let dmg = if st.light { 1.0 } else { 0.05 };
    singe(m, dmg, t, out);
}

/// 着る場所（0 頭・1 胴・2 脚・3 足）。手に持たせる物は None。
pub fn slot_of(name: &str, info: Option<&ItemInfo>) -> Option<usize> {
    match info.and_then(|i| i.armour.as_deref()) {
        Some("head") => return Some(0),
        Some("chest") => return Some(1),
        Some("legs") => return Some(2),
        Some("feet") => return Some(3),
        _ => {}
    }
    let n = name.trim_start_matches("minecraft:");
    if n == "carved_pumpkin" || n.ends_with("_skull") || (n.ends_with("_head") && n != "piston_head") || n.ends_with("_helmet") {
        Some(0)
    } else if n == "elytra" || n.ends_with("_chestplate") {
        Some(1)
    } else if n.ends_with("_leggings") {
        Some(2)
    } else if n.ends_with("_boots") {
        Some(3)
    } else {
        None
    }
}

/// 手が空で触った: 取る場所（触った高さ。Java/BDS と同じ区切り）。何も無ければ None。
/// 戻り値: Some(None) = 手の物、Some(Some(i)) = 防具 i。
fn take_slot(st: &Stand, hand: &Option<Stack>, y: Option<f32>) -> Option<Option<usize>> {
    let has = |i: usize| st.armor[i].is_some();
    if let Some(y) = y {
        if (0.1..0.55).contains(&y) && has(3) {
            return Some(Some(3));
        }
        if (0.9..1.6).contains(&y) && has(1) {
            return Some(Some(1));
        }
        if (0.4..1.2).contains(&y) && has(2) {
            return Some(Some(2));
        }
        if y >= 1.6 && has(0) {
            return Some(Some(0));
        }
    }
    // 高さで決まらない（当たった所が来ない・その場所が空）: 手 → 頭 → 胴 → 脚 → 足
    if hand.is_some() {
        return Some(None);
    }
    (0..4).find(|&i| has(i)).map(Some)
}

/// MobArmorEquipment（32: 頭・胴・脚・足・体）
pub fn armor_packet(rid: u64, st: &Stand, t: &Tables) -> Vec<u8> {
    packet(32, |w| {
        w.varu64(rid);
        for a in &st.armor {
            write_instance(w, a, t);
        }
        write_instance(w, &None, t);
    })
}

/// 着ている物・手の物を見ている人へ
pub fn show(m: &Mob, t: &Tables, out: &mut Outbox) {
    let Some(st) = m.stand.as_ref() else { return };
    send_to(out, &m.viewers, &armor_packet(m.rid, st, t));
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, t));
    send_to(out, &m.viewers, &crate::game::inventory::mob_equipment(m.rid, &st.offhand, 1, 0, t));
}

/// 新しく見えた人へ（mobs::tick の見せる処理から）
pub fn show_to(m: &Mob, t: &Tables, out: &mut Outbox, to: ConnId) {
    let Some(st) = m.stand.as_ref() else { return };
    out.push(to, armor_packet(m.rid, st, t));
    out.push(to, crate::game::inventory::mob_equipment(m.rid, &m.equipment, 0, 0, t));
    if st.offhand.is_some() {
        out.push(to, crate::game::inventory::mob_equipment(m.rid, &st.offhand, 1, 0, t));
    }
}

/// /replaceitem entity の置き場所
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Slot {
    Armor(usize),
    Main,
    Off,
}

/// 着せたときの音（BDS 1.26.66 の /replaceitem で見た形）。防具は素材ごと、その場所の防具でない物は鳴らない、
/// 左手は generic、右手は鳴らない。鳴る所: 頭は高さの 0.85、足は足元、ほかは真ん中。
pub fn equip_sound(name: &str, info: Option<&ItemInfo>, slot: Slot) -> Option<(&'static str, f32)> {
    let n = name.trim_start_matches("minecraft:");
    let at = |i: usize| match i {
        0 => 0.85,
        3 => 0.0,
        _ => 0.5,
    };
    match slot {
        Slot::Main => None,
        Slot::Off => Some(("armor.equip_generic", 0.5)),
        Slot::Armor(i) => {
            if slot_of(name, info) != Some(i) {
                return None;
            }
            let snd = if n == "elytra" {
                "armor.equip_elytra"
            } else if n.starts_with("leather_") || n == "turtle_helmet" {
                // カメの甲羅は革の音（BDS 1.26.70.3 のディスペンサーで）
                "armor.equip_leather"
            } else if n.starts_with("chainmail_") {
                "armor.equip_chain"
            } else if n.starts_with("iron_") {
                "armor.equip_iron"
            } else if n.starts_with("golden_") {
                "armor.equip_gold"
            } else if n.starts_with("diamond_") {
                "armor.equip_diamond"
            } else if n.starts_with("netherite_") {
                "armor.equip_netherite"
            } else if n.starts_with("copper_") {
                "armor.equip_copper"
            } else {
                "armor.equip_generic"
            };
            Some((snd, at(i)))
        }
    }
}

/// /replaceitem entity で着せる・持たせる（None = 外す）。keep で何か入っていれば Err。
pub fn replace(m: &mut Mob, slot: Slot, item: Option<Stack>, keep: bool, t: &Tables, out: &mut Outbox) -> Result<(), ()> {
    let h = m.def().height;
    let Some(st) = m.stand.as_mut() else { return Err(()) };
    let cell = match slot {
        Slot::Armor(i) => &mut st.armor[i],
        Slot::Main => &mut m.equipment,
        Slot::Off => &mut st.offhand,
    };
    if keep && cell.is_some() {
        return Err(());
    }
    let snd = item.as_ref().and_then(|x| equip_sound(t.name(x.id), t.info(x.id), slot));
    *cell = item;
    m.persistent = true;
    show(m, t, out);
    if let Some((name, y)) = snd {
        let p = [m.pos[0], m.pos[1] + h * y, m.pos[2]];
        send_to(out, &m.viewers, &super::said(m, name, p));
    }
    Ok(())
}

/// 置く向き: 置いた人の方を向く（45 度刻み）
pub fn place_yaw(player_yaw: f32) -> f32 {
    let y = ((player_yaw + 180.0) / 45.0).round() * 45.0;
    y.rem_euclid(360.0)
}

/// 落とす物と落とす所。防具立てのアイテムは足 +1.125 の真ん中、着ていた物は体の中のどこか（BDS の出方）。着ていた物は外す。
fn drops(m: &mut Mob, item: bool, shared: &Shared, rng: &mut Rng) -> Vec<(Stack, [f32; 3])> {
    let p = m.pos;
    let (w, h) = (m.def().width, m.def().height);
    let mut v = vec![];
    if item {
        if let Some(info) = shared.tables.by_name("minecraft:armor_stand") {
            v.push((Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }, [p[0], p[1] + 1.125, p[2]]));
        }
    }
    let mut worn: Vec<Stack> = vec![];
    if let Some(st) = m.stand.as_mut() {
        worn.extend(st.armor.iter_mut().filter_map(|a| a.take()));
        worn.extend(st.offhand.take());
    }
    worn.extend(m.equipment.take());
    for x in worn {
        let at = [p[0] + (rng.f32() - 0.5) * w, p[1] + rng.f32() * h, p[2] + (rng.f32() - 0.5) * w];
        v.push((x, at));
    }
    v
}

/// 破片と壊れた音（LevelEvent 2017 = 防具立ての破片（data 1）・1060 = 壊れた音。足の位置）
fn broke_effects(m: &Mob, out: &mut Outbox) {
    send_to(out, &m.viewers, &pk::level_event(2017, m.pos, 1));
    send_to(out, &m.viewers, &pk::level_event(1060, m.pos, 0));
}

fn spawn_drops(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, list: Vec<(Stack, [f32; 3])>, rng: &mut Rng) {
    for (st, at) in list {
        let v = [(rng.f32() - 0.5) * 0.2, 0.2, (rng.f32() - 0.5) * 0.2];
        // BDS は防具立ての物をすぐ拾える（出た tick に拾った。12/7 測った）
        ents.spawn_item(shared, sessions, out, st, at, v, 0);
    }
}

/// 壊れ方ごとの音・破片と落とす物（attack・on_death から）
fn finish(m: &mut Mob, death: Death, shared: &Shared, rng: &mut Rng, out: &mut Outbox) -> Vec<(Stack, [f32; 3])> {
    match death {
        Death::Broke => {
            broke_effects(m, out);
            drops(m, true, shared, rng)
        }
        Death::Creative => {
            broke_effects(m, out);
            vec![]
        }
        Death::Kill => drops(m, false, shared, rng),
        Death::Silent => vec![],
    }
}

/// 体力が 0 になった（矢・爆発・/kill など）: 倒れずに消える。mobs::on_death から。
pub fn on_death(m: &mut Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    m.dead = Some(19); // 次の tick で消える（倒れる動きは出さない）
    let death = m.stand.as_ref().map(|s| s.death).unwrap_or_default();
    let list = finish(m, death, shared, rng, out);
    if super::dbg() {
        eprintln!("防具立て: {} が壊れた（{death:?}・{} 個落とす）", m.rid, list.len());
    }
    spawn_drops(ents, shared, sessions, out, list, rng);
}

/// プレイヤーが殴った（届く距離は mobs::player_attack で確かめてある）。
pub fn attack(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, attacker: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) {
    let Some(a) = sessions.get(&attacker) else { return };
    let creative = a.game_mode == 1;
    let who = a.identity.display_name.clone();
    let Some(m) = ents.mobs.list.get_mut(&target) else { return };
    if m.dead.is_some() || m.health <= 0.0 || m.stand.is_none() {
        return;
    }
    let struck_now = struck(m, creative, out);
    // 殴った武器は傷む（BDS 1.26.70.3: 鉄の剣で 1 回殴ると 1）
    if let Some(a) = sessions.get_mut(&attacker).filter(|a| matches!(a.game_mode, 0 | 2)) {
        let held = a.inv.held().cloned();
        let info = held.as_ref().and_then(|h| shared.tables.info(h.id));
        crate::game::survival::wear_on_hit(a, shared, held, info, serde_json::Value::Null);
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return };
    let death = match struck_now {
        Struck::Shook => {
            if super::dbg() {
                eprintln!("防具立て: {who} が {target} を殴る（揺れる）");
            }
            return;
        }
        Struck::Broke => Death::Broke,
        Struck::Creative => Death::Creative,
    };
    let list = finish(m, death, shared, rng, out);
    if super::dbg() {
        eprintln!("防具立て: {who} が {target} を壊した（{death:?}・{} 個落とす）", list.len());
    }
    // BDS と同じく、落とす物を出してから消す
    spawn_drops(ents, shared, sessions, out, list, rng);
    ents.mobs.remove(shared, target, out);
}

/// プレイヤーが触った。何かしたら true（名札は false を返して life.rs へ）。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, click: Option<[f32; 3]>, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let sneaking = s.body.sneaking;
    let held = s.inv.held().cloned();
    let who = s.identity.display_name.clone();
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() || m.stand.is_none() {
        return false;
    }
    let held_name = held.as_ref().map(|h| shared.tables.name(h.id).to_string()).unwrap_or_default();
    if held_name == "minecraft:name_tag" {
        return false;
    }
    // しゃがんで触る: 姿勢を変える
    if sneaking {
        let st = m.stand.as_mut().unwrap();
        st.pose = (st.pose + 1) % POSES;
        m.meta_dirty = true;
        m.persistent = true;
        if super::dbg() {
            eprintln!("防具立て: {who} が {target} の姿勢を {} に", st.pose);
        }
        return true;
    }
    let c = m.center();
    match held {
        Some(h) => {
            // 持っている物を着せる・持たせる（あった物と入れ替え）
            let slot = slot_of(&held_name, shared.tables.info(h.id));
            let mut one = h.clone();
            one.count = 1;
            one.stack_id = 0;
            let old = match slot {
                Some(i) => m.stand.as_mut().unwrap().armor[i].replace(one),
                None => m.equipment.replace(one),
            };
            m.persistent = true;
            show(m, &shared.tables, out);
            send_to(out, &m.viewers, &super::said(m, "armor.equip_generic", c));
            if super::dbg() {
                eprintln!("防具立て: {who} が {target} の {} に {held_name} を置く（あった物 {:?}）", slot.map(|i| ["頭", "胴", "脚", "足"][i]).unwrap_or("手"), old.as_ref().map(|o| shared.tables.name(o.id).to_string()));
            }
            super::life::use_held(sessions, shared, id, old, out);
            if let Some(s) = sessions.get_mut(&id) {
                s.events.push(crate::game::session::Event::Equipment);
            }
            true
        }
        None => {
            // 手が空: 触った高さの物を取って手に持つ
            let y = click.filter(|p| p.iter().any(|v| *v != 0.0)).map(|p| if (-0.5..2.5).contains(&p[1]) { p[1] } else { p[1] - m.pos[1] });
            let st = m.stand.as_mut().unwrap();
            let Some(which) = take_slot(st, &m.equipment, y) else { return false };
            let got = match which {
                Some(i) => st.armor[i].take(),
                None => m.equipment.take(),
            };
            let Some(got) = got else { return false };
            show(m, &shared.tables, out);
            if super::dbg() {
                eprintln!("防具立て: {who} が {target} の {} から {} を取る（高さ {y:?}）", which.map(|i| ["頭", "胴", "脚", "足"][i]).unwrap_or("手"), shared.tables.name(got.id));
            }
            let Some(s) = sessions.get_mut(&id) else { return true };
            let slot = s.inv.held_slot as usize;
            s.inv.set(Inv::Main, slot, Some(got));
            s.resend_slot(slot);
            s.events.push(crate::game::session::Event::Equipment);
            true
        }
    }
}

// ---- 保存 ----

pub(super) fn item_list(v: &[Option<Stack>], t: &Tables, blocks: &crate::data::Blocks) -> Value {
    Value::List(
        10,
        v.iter()
            .enumerate()
            .map(|(i, s)| {
                Value::Compound(match s {
                    Some(s) => crate::game::inventory::stack_to_nbt(s, i as u8, t, blocks),
                    None => Compound::new().with("Count", Value::Byte(0)).with("Damage", Value::Short(0)).with("Name", Value::String(String::new())).with("WasPickedUp", Value::Byte(0)),
                })
            })
            .collect(),
    )
}

pub(super) fn read_list(c: &Compound, k: &str, t: &Tables) -> Vec<Option<Stack>> {
    match c.get(k) {
        Some(Value::List(_, l)) => l
            .iter()
            .map(|v| match v {
                Value::Compound(e) => crate::game::inventory::stack_from_nbt(e, t).map(|x| x.1).filter(|s| s.count > 0),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// BDS と同じ名前で書く（Armor 4・Mainhand 1・Offhand 1・Pose）
pub fn save(m: &Mob, c: &mut Compound, t: &Tables, blocks: &crate::data::Blocks) {
    let Some(st) = m.stand.as_ref() else { return };
    c.insert("Armor", item_list(&st.armor, t, blocks));
    c.insert("Mainhand", item_list(std::slice::from_ref(&m.equipment), t, blocks));
    c.insert("Offhand", item_list(std::slice::from_ref(&st.offhand), t, blocks));
    c.insert("Pose", Value::Compound(Compound::new().with("PoseIndex", Value::Int(st.pose)).with("LastSignal", Value::Int(0))));
}

pub fn load(m: &mut Mob, c: &Compound, t: &Tables) {
    let Some(st) = m.stand.as_mut() else { return };
    for (i, a) in read_list(c, "Armor", t).into_iter().take(4).enumerate() {
        st.armor[i] = a;
    }
    st.offhand = read_list(c, "Offhand", t).into_iter().next().flatten();
    m.equipment = read_list(c, "Mainhand", t).into_iter().next().flatten();
    st.pose = c.compound("Pose").and_then(|p| p.int("PoseIndex")).unwrap_or(0).clamp(0, POSES as i64 - 1) as i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slots() {
        assert_eq!(slot_of("minecraft:carved_pumpkin", None), Some(0));
        assert_eq!(slot_of("minecraft:zombie_head", None), Some(0));
        assert_eq!(slot_of("minecraft:piston_head", None), None);
        assert_eq!(slot_of("minecraft:turtle_helmet", None), Some(0));
        assert_eq!(slot_of("minecraft:elytra", None), Some(1));
        assert_eq!(slot_of("minecraft:iron_leggings", None), Some(2));
        assert_eq!(slot_of("minecraft:diamond_boots", None), Some(3));
        assert_eq!(slot_of("minecraft:diamond_sword", None), None);
    }
    #[test]
    fn take_by_height() {
        let one = Some(Stack { id: 1, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
        let st = Stand { armor: [one.clone(), None, None, one.clone()], ..Default::default() };
        assert_eq!(take_slot(&st, &None, Some(0.3)), Some(Some(3)));
        assert_eq!(take_slot(&st, &None, Some(1.8)), Some(Some(0)));
        assert_eq!(take_slot(&st, &one, Some(1.0)), Some(None));
        assert_eq!(take_slot(&st, &None, None), Some(Some(0)));
        assert_eq!(take_slot(&Stand::default(), &None, Some(1.0)), None);
    }
    #[test]
    fn yaw() {
        assert_eq!(place_yaw(0.0), 180.0);
        assert_eq!(place_yaw(100.0), 270.0);
        assert_eq!(place_yaw(-170.0), 0.0);
    }
}
