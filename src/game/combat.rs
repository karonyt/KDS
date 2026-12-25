//! 戦闘（PvP）: InventoryTransaction の UseItemOnEntity（攻撃）でほかのプレイヤーを殴る。
//! 攻撃力・クリティカル・ノックバック・無敵時間・防具の軽減・道具の耐久は dragonfly の player.AttackEntity にそろえる。
//! 届く距離は遠くの国の人のラグを見込んで広め（体の箱までの距離でサバイバル 6・クリエイティブ 8）。巻き戻しはまだ。

use super::effects;
use super::players::Outbox;
use super::session::{Session, Shared, State};
use super::survival::{self, Source};
use crate::config::Permission;
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;

/// 体の箱（足元から 0.6×1.8）までのいちばん近い距離。
fn dist_to_box(eye: [f32; 3], target_eye: [f32; 3]) -> f32 {
    let feet = target_eye[1] - 1.62;
    let c = [
        eye[0].clamp(target_eye[0] - 0.3, target_eye[0] + 0.3),
        eye[1].clamp(feet, feet + 1.8),
        eye[2].clamp(target_eye[2] - 0.3, target_eye[2] + 0.3),
    ];
    (0..3).map(|i| (eye[i] - c[i]).powi(2)).sum::<f32>().sqrt()
}

/// 人が人に傷を付けてよいか（殴る・人が撃った飛び道具）。
/// - 既定: gamerule pvp。
/// - KARO_PVP_REQUIRE_TAG=<タグ> を置いた鯖（12/20 #1547 かろん決定: ダンジョン 5 台に karoearth:hunter_pvp_on）では、
///   両方がそのタグを持っているときだけ。gamerule pvp より先に見る（ゲートのダンジョン 1〜3 は level.dat の pvp=0 のため）。
/// 当たってよくない人には、飛び道具はすり抜ける（arrows.rs・thrown.rs。かろん「攻撃当たらない時はプレイヤーすり抜けてね」）。
pub fn pvp_allowed(shared: &Shared, a: &Session, t: &Session) -> bool {
    pvp_allowed_by(shared, a, t, "entity_attack")
}

/// pvp_allowed の、傷の原因つき（人が撃った矢・投げた物は "projectile"）。
/// 行動パックの player.json の damage_sensor で止められる傷も、当たってよくない傷として扱う（player_sensor_blocks）
pub fn pvp_allowed_by(shared: &Shared, a: &Session, t: &Session, cause: &str) -> bool {
    let rule = match pvp_tag(&PVP_TAG) {
        Some(tag) => a.extra.tags.iter().any(|x| x == tag) && t.extra.tags.iter().any(|x| x == tag),
        None => shared.body.gamerules.bool("pvp"),
    };
    rule && !player_sensor_blocks(&t.extra.tags, &a.extra.tags, cause)
}

/// 行動パックの minecraft:player の damage_sensor（base の components）が、人 a（tags_other）から人 t（tags_self）への
/// 原因 cause の傷を止めるか。Earth の karoearth / KaroEarthDungeon の player.json は
/// 「other が mc_notp を持つ → deals_damage: false」（ボス戦・イベントの参加者に付く）と、attack で other が namahage / yoyaku。
/// 12/21 まで KDS は人の damage_sensor を見ておらず、Earth のボス戦で PvP ができていた（かろん報告）。
/// 見る test は has_tag（self・other）・has_damage・is_family（player）だけ。ほかの test のある trigger は合わない扱い（傷は通す）
fn player_sensor_blocks(tags_self: &[String], tags_other: &[String], cause: &str) -> bool {
    let Some(sensors) = crate::game::addon::get().and_then(|a| a.entities.iter().find(|e| e.id == "minecraft:player")).and_then(|e| e.base.sensors.as_ref()) else {
        return false;
    };
    sensor_list_blocks(sensors, tags_self, tags_other, cause)
}

fn sensor_list_blocks(sensors: &[crate::game::addon_entities::Sensor], tags_self: &[String], tags_other: &[String], cause: &str) -> bool {
    use crate::game::bp::filter::{FEnv, Subj, Test, Val, T};
    struct E<'a> {
        me: &'a [String],
        other: &'a [String],
        cause: &'a str,
    }
    impl FEnv for E<'_> {
        fn get(&mut self, t: &Test) -> Option<Val> {
            let text = crate::game::bp::molang::sym_str(t.val.s());
            let tags = match t.subj {
                Subj::Me => self.me,
                Subj::Other | Subj::Damager => self.other,
                _ => return None,
            };
            match t.t {
                T::HasTag => Some(Val::B(tags.iter().any(|x| x == text))),
                T::IsFamily => Some(Val::B(text == "player")),
                T::HasDamage if t.subj == Subj::Me => Some(Val::B(text == self.cause || alias(text) == self.cause)),
                _ => None,
            }
        }
    }
    fn alias(s: &str) -> &str {
        match s {
            "attack" => "entity_attack",
            "fire_tick" => "fire",
            "block_explosion" => "entity_explosion",
            x => x,
        }
    }
    for s in sensors {
        if s.cause.as_deref().is_some_and(|c| c != cause && alias(c) != cause) {
            continue;
        }
        if !s.filters.is_true() && !s.filters.eval(&mut E { me: tags_self, other: tags_other, cause }) {
            continue;
        }
        // 合った最初の trigger で決まる（BDS と同じ）
        return !s.deals;
    }
    false
}

/// 環境変数 KARO_PVP_REQUIRE_TAG、無ければ作業フォルダの karo-pvp-require-tag.txt（1 行目）。
/// ファイルも見るのは、本体の入れ替え（USR1・exec）では環境変数が前の本体のままで、unit に足しても再起動まで効かないため
fn pvp_tag(cell: &'static std::sync::OnceLock<Option<String>>) -> &'static Option<String> {
    cell.get_or_init(|| {
        std::env::var("KARO_PVP_REQUIRE_TAG")
            .ok()
            .or_else(|| std::fs::read_to_string("karo-pvp-require-tag.txt").ok().and_then(|s| s.lines().next().map(str::to_string)))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

static PVP_TAG: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// 撃った人がもういない・分からないとき（タグの鯖では当てない）
pub fn pvp_allowed_unknown(shared: &Shared) -> bool {
    pvp_tag(&PVP_TAG).is_none() && shared.body.gamerules.bool("pvp")
}

/// attacker が runtime id = target の人を殴る。
pub fn attack(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, attacker: ConnId, target_rid: u64, out: &mut Outbox) {
    let Some(tid) = sessions.iter().find(|(_, s)| s.runtime_id == target_rid && s.state == State::InGame).map(|(&id, _)| id) else { return };
    if tid == attacker {
        return;
    }
    let (a, t) = (&sessions[&attacker], &sessions[&tid]);
    if a.dead || t.dead || a.game_mode == 6 || a.permission == Permission::Visitor || a.ability_denied(crate::proto::packets::ability::ATTACK_PLAYERS) || !pvp_allowed(shared, a, t) {
        return;
    }
    let reach = if a.game_mode == 1 { 8.0 } else { 6.0 };
    let d = dist_to_box(a.position, t.position);
    if d > reach {
        if std::env::var_os("KARO_DEBUG").is_some() {
            eprintln!("攻撃: {} → {} 遠すぎる {d:.2}", a.identity.display_name, t.identity.display_name);
        }
        return;
    }
    let held = a.inv.held().cloned();
    let info = held.as_ref().and_then(|h| shared.tables.info(h.id));
    let ench = held.as_ref().map(survival::enchantments).unwrap_or_default();
    let lvl = |id: i32| ench.iter().find(|e| e.0 == id).map(|e| e.1).unwrap_or(0);
    let fx = &a.body.effects;
    let mut dmg = melee_damage(a, info, &ench, Target::Player);
    let sharp = lvl(9);
    let critical = super::spear::override_damage().is_none() && a.falling() && !a.body.sprinting && !a.body.flying && !fx.has(effects::SLOW_FALLING) && !fx.has(effects::BLINDNESS);
    if critical {
        dmg *= 1.5;
    }
    let (apos, aname, agm) = (a.position, a.identity.display_name.clone(), a.game_mode);
    let (kb_lvl, sprinting) = (lvl(12), a.body.sprinting);
    let fire = lvl(13);
    // 殴る
    let mut pkts: Vec<Vec<u8>> = vec![];
    let t = sessions.get_mut(&tid).unwrap();
    let axe = info.is_some_and(|i| i.tool.as_ref().is_some_and(|x| x.0 == "axe"));
    if survival::try_block(t, shared, apos, dmg, axe) {
        return;
    }
    let smash = info.is_some_and(|i| i.name == "minecraft:mace") && sessions[&attacker].smash_fd() >= 1.5 && !sessions[&attacker].body.flying;
    // karo の entityDamage の殴った物・クリティカル（script/kevents_dmg.rs）
    crate::script::kevents_dmg::hit(target_rid, || crate::script::events::idesc(shared, held.as_ref()), critical);
    let t = sessions.get_mut(&tid).unwrap();
    let dealt = survival::with_breach(lvl(40), || survival::hurt(t, shared, dmg, Source::player(&aname)));
    let (tfeet, tground) = ([t.position[0], t.position[1] - 1.62, t.position[2]], t.fall_distance() == 0.0);
    if smash && dealt > 0.0 {
        smash_area(sessions, None, shared, attacker, target_rid, tfeet, tground, out);
        if let Some(a) = sessions.get_mut(&attacker) {
            after_smash(a, lvl(38));
        }
    }
    let t = sessions.get_mut(&tid).unwrap();
    if std::env::var_os("KARO_DEBUG").is_some() {
        eprintln!("攻撃: {aname} → {} {dmg:.1}（クリティカル {critical}）与えた {dealt:.1} 残り {}", t.identity.display_name, t.health);
    }
    if dealt > 0.0 {
        // 殴られた人を信頼しているキツネ（critters.rs の defend）
        super::mobs::tame::harmed(tid, super::mobs::wither::Tgt::P(attacker));
        // ノックバック（BDS 1.26.66 で測った。ネザライトの防具 1 つで 10% 減る: 4 つで 0.4 → 0.24）
        let resist = kb_resist(t, shared);
        let (vx, vz) = (t.position[0] - apos[0], t.position[2] - apos[2]);
        let l = (vx * vx + vz * vz).sqrt();
        let dir = if l > 0.0 { [vx / l, vz / l] } else { [0.0, 0.0] };
        let v = knockback(dir, kb_lvl, sprinting, resist);
        if !t.dead {
            if fire > 0 {
                survival::set_on_fire(t, 80 * fire);
            }
            pkts.push(pk::set_actor_motion(target_rid, v, 0));
            // BDS はエンチャントか走りの 2 段目でも同じ速さをもう 1 回送る（1.26.66 で測った）
            if kb_lvl > 0 || sprinting {
                pkts.push(pk::set_actor_motion(target_rid, v, 0));
            }
            if critical {
                pkts.push(pk::animate(4, target_rid, 55.0));
            }
            if sharp > 0 {
                pkts.push(pk::animate(5, target_rid, 15.0));
            }
        }
    }
    for p in pkts {
        out.broadcast(sessions, &p, None);
    }
    // 棘の鎧: 殴られた人の防具から殴った人へ
    let ((thorns, spikes), tname) = if dealt > 0.0 {
        let t = sessions.get_mut(&tid).unwrap();
        (survival::thorns(t, shared), t.identity.display_name.clone())
    } else {
        ((0.0, 0), String::new())
    };
    // 殴った人: 疲れ 0.1・手の道具の耐久（剣 1・ほかの道具 2）
    let hit = if crate::script::events::item_dd_on() { crate::script::events::pdesc(&sessions[&tid]) } else { serde_json::Value::Null };
    let a = sessions.get_mut(&attacker).unwrap();
    if thorns > 0.0 {
        survival::hurt(a, shared, thorns, Source { key: "death.attack.thorns", armour: true, resistance: true, fire: false, attacker: Some(tname) });
        let at = [a.position[0], a.position[1] - 0.72, a.position[2]];
        for _ in 0..spikes {
            out.broadcast(sessions, &survival::thorns_sound(at), None);
        }
    }
    let a = sessions.get_mut(&attacker).unwrap();
    if dealt > 0.0 {
        survival::exhaust(a, shared, crate::game::bp::entity::player_vals().ex.attack);
    }
    if matches!(agm, 0 | 2) {
        survival::wear_on_hit(a, shared, held, info, hit);
    }
}

/// 殴られる相手の種類（聖なる力・虫特効が効くか）
#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Player,
    Mob { undead: bool, arthropod: bool },
}

/// 手の物で殴る力（クリティカルの前）。BDS 1.26.66 で測った（12/8 gt-join cmb）:
/// - 武器は表の攻撃力 + 1（ダイヤの剣 8・ネザライトの剣 9・ダイヤの斧 7…）、素手 1
/// - 鋭さは 1.25×レベルを切り捨てて足す（鋭さ I = +1・V = +6）。聖なる力・虫特効も 2.5×レベルを切り捨て（推測）
/// - 力: 1 段ごとに ×1.3 + 1（ダイヤ剣 8 → 力 I 11.4・力 II 15.82、素手 1 → 2.3）
/// - 弱体化: 1 段ごとに ×0.8 − 0.5（ダイヤ剣 8 → 5.9、素手 1 → 0.3）。0 より下げない
pub fn melee_damage(a: &Session, info: Option<&super::items::ItemInfo>, ench: &[(i32, i32)], target: Target) -> f32 {
    let lvl = |id: i32| ench.iter().find(|e| e.0 == id).map(|e| e.1).unwrap_or(0);
    // 槍の突進（spear.rs）: 武器の攻撃力の代わりに速さで決まるダメージ。鋭さ・力などはそのまま足す
    // （BDS 1.26.70.3: 鉄 16 → 鋭さ V で 22・力 II で 29.34。ふつうに殴るのと同じ足し方）
    let mut dmg = match (super::spear::override_damage(), info) {
        (Some(k), _) => k,
        (None, Some(i)) if i.attack > 0 => i.attack as f32 + 1.0,
        _ => 1.0,
    };
    dmg += (1.25 * lvl(9) as f32).floor();
    if let Target::Mob { undead, arthropod } = target {
        if undead {
            dmg += (2.5 * lvl(10) as f32).floor();
        }
        if arthropod {
            dmg += (2.5 * lvl(11) as f32).floor();
        }
    }
    let fx = &a.body.effects;
    for _ in 0..fx.level(effects::STRENGTH) {
        dmg = dmg * 1.3 + 1.0;
    }
    for _ in 0..fx.level(effects::WEAKNESS) {
        dmg = (dmg * 0.8 - 0.5).max(0.0);
    }
    if info.is_some_and(|i| i.name == "minecraft:mace") {
        dmg += smash_bonus(a, lvl(39));
    }
    dmg
}

/// メイスの落下攻撃の上乗せ（1.5 ブロック以上落ちているとき）。
/// ※ BDS で測れていない（gophertunnel から落ちながら殴っても BDS は落下攻撃にしなかった）。minecraft.wiki の式（統合版も同じとある）:
///   最初の 3 ブロックは 1 ブロック 4、次の 5 ブロックは 2、それより先は 1。重撃（density）は 1 ブロックごとに 0.5×段
pub fn smash_bonus(a: &Session, density: i32) -> f32 {
    let fd = a.smash_fd();
    if fd < 1.5 || a.body.flying {
        return 0.0;
    }
    4.0 * fd.min(3.0) + 2.0 * (fd - 3.0).clamp(0.0, 5.0) + (fd - 8.0).max(0.0) + 0.5 * density as f32 * fd
}

/// メイスで落下攻撃をしたあと: 落ちた距離を 0 に戻し（落下の傷を受けない）、ウィンドバーストなら上へ飛ばす。
/// ※ BDS で測れていない・wiki の値（I 1.2・II 1.75・III 2.2、それより上は 1.15 + 0.35×段。I で 8 ブロックほど上がる）
pub fn after_smash(a: &mut Session, wind: i32) {
    a.reset_fall();
    if wind > 0 {
        let v = match wind {
            1 => 1.2,
            2 => 1.75,
            3 => 2.2,
            n => 1.15 + 0.35 * n.min(10) as f32,
        };
        a.queue(pk::set_actor_motion(a.runtime_id, [0.0, v, 0.0], 0));
    }
}

/// 殴られた人のノックバックの速さ [x, y, z]。dir は殴った人から殴られた人への横の向き（長さ 1）、r はノックバック耐性（ネザライト 1 つ 0.1）。
/// BDS 1.26.66 で止まっている人を殴って測った値（12/8 gt-join cmb）から組んだ 2 段の形:
///   1 段目: 横 0.4×(1−r)・縦 f(r)（f(0)=0.4・f(0.1)=0.3928・f(0.4)=0.2488 に合わせた 0.4+0.03r−1.02r²）
///   2 段目（ノックバックのエンチャントか走っているとき）: 今の速さを半分にして P = 0.46×レベル + 0.4×走り を足す
///   （横 P×(1−r)・縦 0.3P×(1−r)）。縦は 0.4 まで。
/// 測った値: ふつう 0.4/0.4・走る 0.6/0.32・I 0.66/0.338・I+走る 1.06/0.4・II 1.12/0.4・II+走る 1.52/0.4・
/// ネザライト 4 つ 0.24/0.2488・ネザライト 4 つに II 0.672/0.29・ネザライト 1 つ 0.36/0.3928
pub fn knockback(dir: [f32; 2], ench: i32, sprint: bool, r: f32) -> [f32; 3] {
    let r = r.clamp(0.0, 1.0);
    let mut h = 0.4 * (1.0 - r);
    let mut v = 0.4 + 0.03 * r - 1.02 * r * r;
    let p = 0.46 * ench.clamp(0, 2) as f32 + if sprint { 0.4 } else { 0.0 };
    if p > 0.0 {
        h = h / 2.0 + p * (1.0 - r);
        v = (v / 2.0 + 0.3 * p * (1.0 - r)).min(0.4);
    }
    [dir[0] * h, v.max(0.0), dir[1] * h]
}

/// ノックバック耐性（ネザライトの防具 1 つにつき 0.1）
pub fn kb_resist(s: &Session, shared: &Shared) -> f32 {
    s.inv.armor.iter().flatten().filter(|x| shared.tables.name(x.id).starts_with("minecraft:netherite_")).count() as f32 * 0.1
}

/// メイスの落下攻撃が当たったとき: 音と、当たった相手のまわり 3.5 ブロックの者を吹き飛ばす。
/// ※ BDS で測れていない。Java の MaceItem（統合版も同じ動きとされる）:
///   音 = 相手が地面にいれば mace.smash_ground（落ちた高さ 5 より上は mace.heavy_smash_ground）、空中なら mace.smash_air。
///   吹き飛ばす力 = (3.5 − 距離) × 0.7 ×（5 より高く落ちていれば 2）×（1 − ノックバック耐性）、上へ 0.7。殴った人と相手は除く
pub fn smash_area(sessions: &mut HashMap<ConnId, Session>, mobs: Option<&mut super::mobs::Mobs>, shared: &Shared, attacker: ConnId, target_rid: u64, center: [f32; 3], target_on_ground: bool, out: &mut Outbox) {
    let Some(a) = sessions.get(&attacker) else { return };
    let fd = a.smash_fd();
    let (dim, arid, akey) = (a.dim, a.runtime_id, super::mobs::tame::owner_key(a));
    let feet = [a.position[0], a.position[1] - 1.62, a.position[2]];
    let snd = if !target_on_ground { "mace.smash_air" } else if fd > 5.0 { "mace.heavy_smash_ground" } else { "mace.smash_ground" };
    out.broadcast(sessions, &super::mobs::mob_sound(snd, feet, "minecraft:player"), None);
    let heavy = if fd > 5.0 { 2.0 } else { 1.0 };
    let power = |d: f32, resist: f32| (3.5 - d) * 0.7 * heavy * (1.0 - resist);
    let mut pkts = vec![];
    for (&id, s) in sessions.iter_mut() {
        if id == attacker || s.runtime_id == target_rid || s.state != State::InGame || s.dead || s.dim != dim || !matches!(s.game_mode, 0 | 2) {
            continue;
        }
        let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
        let v = [f[0] - center[0], f[1] - center[1], f[2] - center[2]];
        let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if d > 3.5 || d < 1e-3 {
            continue;
        }
        let p = power(d, kb_resist(s, shared));
        if p <= 0.0 {
            continue;
        }
        pkts.push(pk::set_actor_motion(s.runtime_id, [v[0] / d * p, 0.7, v[2] / d * p], 0));
    }
    for p in pkts {
        out.broadcast(sessions, &p, None);
    }
    if let Some(m) = mobs {
        for mb in m.list.values_mut() {
            if mb.rid == target_rid || mb.rid == arid || mb.dim != dim || mb.dead.is_some() || mb.stand.is_some() || mb.hang.is_some() || mb.def().vehicle.is_some() {
                continue;
            }
            // 殴った人が飼っている物は吹き飛ばさない（Java と同じ）
            if mb.owner == Some(akey) {
                continue;
            }
            let v = [mb.pos[0] - center[0], mb.pos[1] - center[1], mb.pos[2] - center[2]];
            let d = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if d > 3.5 || d < 1e-3 {
                continue;
            }
            let k = super::mobs::more2::kb_resist(mb).unwrap_or(mb.def().kb_resist);
            let p = power(d, k);
            if p <= 0.0 {
                continue;
            }
            mb.vel = [mb.vel[0] + v[0] / d * p, mb.vel[1] + 0.7, mb.vel[2] + v[2] / d * p];
            mb.on_ground = false;
            let vel = mb.vel;
            super::mobs::send_to_viewers(mb, out, &pk::set_actor_motion(mb.rid, vel, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::addon_entities::Sensor;

    /// Earth の karoearth / KaroEarthDungeon の player.json の damage_sensor（12/21 本番から写した）
    fn earth_sensors() -> Vec<Sensor> {
        let j: serde_json::Value = serde_json::from_str(
            r#"[{"on_damage":{"filters":{"all_of":[{"test":"has_tag","subject":"other","operator":"==","value":"mc_notp"}]}},"deals_damage":false},
                {"on_damage":{"filters":{"all_of":[{"test":"has_damage","subject":"self","operator":"==","value":"attack"},{"test":"has_tag","subject":"other","operator":"==","value":"namahage"}]}},"deals_damage":false},
                {"on_damage":{"filters":{"all_of":[{"test":"has_damage","subject":"self","operator":"==","value":"attack"},{"test":"has_tag","subject":"other","operator":"==","value":"yoyaku"}]}},"deals_damage":false}]"#,
        )
        .unwrap();
        let props = |_: &str| None;
        j.as_array()
            .unwrap()
            .iter()
            .map(|x| Sensor {
                cause: None,
                deals: x["deals_damage"].as_bool().unwrap_or(true),
                multiplier: 1.0,
                event: None,
                only: None,
                script: true,
                filters: crate::game::bp::filter::parse(&x["on_damage"]["filters"], &props),
                target: crate::game::bp::filter::Subj::Me,
                side_effects: false,
            })
            .collect()
    }

    #[test]
    fn player_damage_sensor_mc_notp() {
        let s = earth_sensors();
        let t = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // 殴った人が mc_notp → 止める（殴る・撃つどちらも）
        assert!(sensor_list_blocks(&s, &t(&[]), &t(&["mc_notp"]), "entity_attack"));
        assert!(sensor_list_blocks(&s, &t(&[]), &t(&["x", "mc_notp"]), "projectile"));
        // 殴られた人だけが mc_notp → 通す（BDS の player.json は other を見る）
        assert!(!sensor_list_blocks(&s, &t(&["mc_notp"]), &t(&[]), "entity_attack"));
        // namahage・yoyaku は殴るときだけ
        assert!(sensor_list_blocks(&s, &t(&[]), &t(&["namahage"]), "entity_attack"));
        assert!(!sensor_list_blocks(&s, &t(&[]), &t(&["namahage"]), "projectile"));
        assert!(sensor_list_blocks(&s, &t(&[]), &t(&["yoyaku"]), "entity_attack"));
        // タグ無し → 通す
        assert!(!sensor_list_blocks(&s, &t(&[]), &t(&["hunter"]), "entity_attack"));
    }
}
