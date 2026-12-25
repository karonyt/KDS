//! モブが周りから受ける傷（溺れる・埋まる・マグマ・粉雪・ベリー・ウィザーローズ・奈落・水に弱いモブ）。mod.rs の「体の動き」のあと、毎 tick。
//!
//! 12/22 まで KDS のモブは、溶岩・火・サボテン・落下・日光のほかは何も受けなかった（水にもブロックの中にもいくらでもいられた）。
//! 量と間隔は BDS 1.26.70.3 で 85 種を 1 体ずつ囲って測った（12/22 KaroMbB・KaroMbD）:
//! - 溺れる: 息 15 秒（301 tick め）から 10 tick ごとに 2。水で息をするモブ・息の部品の無いモブ（アイアンゴーレムなど）は溺れない。
//!   ハチは息が 0 で、21 tick めから 20 tick ごと。陸で息のできないモブ（魚・イカ・オウムガイ・オタマジャクシ）は陸で同じ
//! - 水に触れるだけで 1（10 tick ごと）: ブレイズ・エンダーマン・ストライダー・スノーゴーレム（hurt_on_condition）
//! - 埋まる: 目のマスが光を通さないまるごとのブロックなら、8 tick めから 10 tick ごとに 2
//! - マグマ: 立っている間 10 tick ごとに 1。粉雪: 140 tick で凍え切り、40 tick ごとに 1（ブレイズ・ストライダーなどは 5）
//! - ベリー: 勢いを持って入ると 1。ウィザーローズ: 触れている間 1（10 tick ごと）。奈落: 10 tick ごとに 4

use super::{defs, more, physics, Hit, Mob, Outbox, Shared};
use crate::game::effects as fx;
use crate::game::survival::Kind;

/// 囲まれ方の数え（Mob に 1 つ）
#[derive(Clone, Copy, Default, Debug)]
pub struct Env {
    /// 息ができずにいる tick（負 = 息が戻りつつある、は持たない）
    pub no_air: u16,
    /// 目がブロックに埋まっている tick
    pub bury: u8,
    /// 粉雪で凍えた tick（0〜140）
    pub snow: u8,
    /// 次に奈落の傷を試す tick（Mob::age）
    void_at: u64,
    /// 奈落の傷を断る独自モブが、床に着いてから人の近くで過ごした tick（left_in_void）。0 はまだ床に着いていない
    void_left: u16,
}

/// 傷を断る独自モブを、奈落の床から消すまでの tick。
/// わざと BDS と変えている: BDS では床に残り続ける。それだと「部屋の敵がいなくなったら次の波へ進む」アドオンの仕掛けが、1 体落ちただけで
/// 進まなくなるので、ここだけ今までの動き（−128 で消えていた）を残す。落ちた敵を自分で連れ戻すアドオン（2 秒ごとの見回り）を待ってから消す
const VOID_LEFT: u16 = 600;

/// 凍え切る tick
const SNOW_FULL: u8 = 140;

/// 息: (陸で息ができる, 水で息ができる, もつ tick)。None = 息の部品が無い（1.26.70 の entities/*.json の minecraft:breathable）
fn breath(id: &str) -> Option<(bool, bool, u16)> {
    Some(match id {
        "agent" | "allay" | "armor_stand" | "blaze" | "copper_golem" | "creaking" | "ender_dragon" | "happy_ghast" | "iron_golem" | "magma_cube" | "npc" | "shulker" | "strider" | "vex" | "tripod_camera" => return None,
        "axolotl" | "frog" | "turtle" | "bogged" | "husk" | "parched" | "skeleton" | "skeleton_horse" | "stray" | "wither" | "wither_skeleton" | "zoglin" | "zombie_horse"
        | "zombie_pigman" | "zombie_villager" | "zombie_villager_v2" | "camel_husk" | "drowned" | "frostbite" | "phantom" | "zombie" | "zombie_nautilus" | "elder_guardian" | "guardian" => return None,
        // イルカは 240 秒もつが、KDS のイルカは息つぎに浮かない。コウモリとオウムは、BDS では水から飛び立つが KDS では水の中に残る。溺れさせない
        "dolphin" | "bat" | "parrot" => return None,
        "cod" | "glow_squid" | "nautilus" | "pufferfish" | "salmon" | "squid" | "tropicalfish" => (false, true, 300),
        "tadpole" => (false, true, 160),
        "bee" => (true, false, 0),
        _ => (true, false, 300),
    })
}

/// スクリプトの applyDamage(cause: suffocation) が効かない（false が返る）モブ: 陸で息をするもの。
/// BDS 1.26.70.3 で 90 種のうち 76 種（魚・イカ・オタマジャクシ・息の部品の無いものだけ効く）
pub fn no_script_suffocation(id: &str) -> bool {
    !matches!(
        id.strip_prefix("minecraft:").unwrap_or(""),
        "" | "blaze" | "cod" | "copper_golem" | "creaking" | "ender_crystal" | "glow_squid" | "iron_golem" | "nautilus" | "pufferfish" | "salmon" | "squid" | "strider" | "tadpole" | "tropicalfish" | "vex"
    )
}

/// 水に触れるだけで傷むモブ（entities/*.json の hurt_on_condition: in_contact_with_water）。スノーゴーレムの雨は critters.rs
fn water_hurts(id: &str) -> bool {
    matches!(id, "blaze" | "enderman" | "strider" | "snow_golem")
}

/// 粉雪で凍えないモブ: 凍結の効果が付かないもの（アンデッド・クリーキング・シロクマ・スノーゴーレム・ウィザー）。硫黄キューブだけは凍える
fn snow_immune(m: &Mob, id: &str) -> bool {
    id != "sulfur_cube" && more::immune(m, fx::FREEZING)
}

/// 凍えに弱いモブ（傷が 5 倍）
fn snow_weak(id: &str) -> bool {
    matches!(id, "blaze" | "magma_cube" | "strider")
}

/// 埋まっても窒息しないモブ（アイアンゴーレム: BDS 1.26.70.3・bp/KaroMbB の「埋まる」で傷なし。同じ所の牛・村人は傷つく）
fn wall_immune(id: &str) -> bool {
    matches!(id, "polar_bear" | "vex" | "shulker" | "iron_golem")
}

pub struct Near {
    /// tick の初めの速さ（歩く力・押す力を足す前）
    pub vel: [f32; 3],
    /// 体が水に触れている（mod.rs の in_water）
    pub water: bool,
    /// 雨・雪が降っている
    pub raining: bool,
}

/// 足もとの段の、体の箱がかかるマスにウィザーローズがあるか
fn in_rose(m: &Mob, t: &mut physics::Terrain, sh: &Shared) -> bool {
    let (hw, y) = ((m.size().0 * 0.5 - 0.01).max(0.0), (m.pos[1] + 0.01).floor() as i32);
    let r = |v: f32| (v - hw).floor() as i32..=(v + hw).floor() as i32;
    r(m.pos[0]).any(|x| r(m.pos[2]).any(|z| matches!(t.kind(sh, [x, y, z]), Some(Kind::WitherRose))))
}

/// 1 体の 1 tick。体力が尽きたら true
pub(super) fn tick(m: &mut Mob, t: &mut physics::Terrain, sh: &Shared, n: &Near, out: &mut Outbox) -> bool {
    let d: &'static defs::MobDef = m.def();
    // 防具立てはウィザーローズだけ: 触れている間 10 tick ごとに 1 で、51 tick 目に壊れる（BDS 1.26.70.3 12/24 bp/KaroAs1。前は残った）
    if m.stand.is_some() && m.dead.is_none() && m.health > 0.0 {
        return m.age >= m.immune_until && in_rose(m, t, sh) && m.hurt(1.0, &hit("wither"), out) > 0.0 && m.health <= 0.0;
    }
    if d.vehicle.is_some() || m.stand.is_some() || m.hang.is_some() || m.dead.is_some() || m.health <= 0.0 || m.boss || d.id == super::npc::ID {
        return false;
    }
    let vanilla = d.custom.is_none();
    let id = d.id.strip_prefix("minecraft:").unwrap_or(&d.id);
    let (w, h) = m.size();
    let mut dmg: [(f32, &'static str); 7] = [(0.0, ""); 7];
    // 奈落（足もとが下限の 16 マス下より下）。アドオンの独自モブも同じ（BDS 1.26.70.3 12/24: 10 tick ごとに 4 で、床の上で倒れた。damage_sensor で
    // 断る物は傷つかずに床に残り、センサーの出来事は毎 tick 起きた）。ここでは断られても 10 tick おき（床に残った敵がスクリプトを毎 tick 起こさない）
    let void = crate::world::terrain_gen::in_void(m.pos[1]);
    if !void {
        m.env.void_left = 0;
    } else if m.env.void_left == 0 && m.on_ground && m.pos[1] < crate::world::terrain_gen::void_floor(m.dim) + 0.01 {
        // 床に着いた。上にいる人を追って跳ね続ける敵もいるので、ここからは跳ねている間も数える
        m.env.void_left = 1;
    }
    // この tick で消える高さ（gone_y。エンドクリスタルは奈落に入ってすぐ）なら、傷つけずに消す
    if void && m.pos[1] >= gone_y(d, m.dim) && m.age >= m.env.void_at && !(m.age < m.immune_until && m.last_damage >= 4.0) {
        m.env.void_at = m.age + 10;
        dmg[0] = (4.0, "void");
    }
    // 目のマス: 水なら息、まるごとのブロックなら窒息。独自モブは行動パックの breathable だけ（custom_ai.rs）
    if vanilla {
        let e = m.eye();
        let q = [e[0].floor() as i32, e[1].floor() as i32, e[2].floor() as i32];
        let b = t.block(sh, q);
        let mut solid = false;
        let mut wet = false;
        if b != sh.air {
            let k = sh.body.kinds.get(&b).copied();
            let column = matches!(k, Some(Kind::Water(_))) && sh.blocks.by_hash(b).is_some_and(|x| x.name == "minecraft:bubble_column");
            wet = !column && t.is_water(sh, q) && {
                // 水面より下か（流れて浅い水は目が出る。survival.rs の look_around と同じ）
                let depth = match k {
                    Some(Kind::Water(x)) if x < 8 => x as f32 + 1.0,
                    _ => 1.0,
                };
                e[1] < (q[1] + 1) as f32 - (depth / 9.0 - 0.111_111_11)
            };
            solid = !wet
                && !matches!(k, Some(Kind::Water(_) | Kind::Lava))
                && sh.tables.blocks.get(&b).is_some_and(|p| p.diffuse.is_none() && p.boxes.iter().any(|b| b[0] <= 0.0 && b[1] <= 0.0 && b[2] <= 0.0 && b[3] >= 1.0 && b[4] >= 1.0 && b[5] >= 1.0));
        }
        // 人が操っている乗り物・ほかに乗っているモブは、位置が乗り物で決まるので埋まりは見ない
        if solid && m.mount.is_none() && m.rider.is_none() && !super::vlife::is_sleeping(m) && !wall_immune(id) {
            m.env.bury = m.env.bury.saturating_add(1);
            if m.env.bury >= 7 {
                dmg[1] = (2.0, "suffocation");
            }
        } else {
            m.env.bury = 0;
        }
        if wet || m.env.no_air > 0 || is_fish(d) {
            match breath(id).filter(|_| !(id == "bee" && m.is_baby())) {
                Some((air, water, hold)) if !(if wet { water } else { air || n.water }) => {
                    m.env.no_air = (m.env.no_air + 1).min(hold + 20);
                    // ハチは息が 0 なので 20 tick ごと、ほかは息が切れたあと無敵時間（10 tick）ごと
                    if hold == 0 {
                        if m.env.no_air >= 20 {
                            m.env.no_air = 0;
                            dmg[2] = (2.0, if wet { "drowning" } else { "suffocation" });
                        }
                    } else if m.env.no_air >= hold {
                        dmg[2] = (2.0, if wet { "drowning" } else { "suffocation" });
                    }
                }
                _ => m.env.no_air = m.env.no_air.saturating_sub(4),
            }
        }
        if water_hurts(id) {
            let rain = |t: &mut physics::Terrain| {
                let p = [m.pos[0].floor() as i32, (m.pos[1] + h).floor() as i32, m.pos[2].floor() as i32];
                n.raining && id != "snow_golem" && m.dim == 0 && t.sky_top(sh, p[0], p[2]) < p[1] && !super::spawn::no_rain_at(sh, p)
            };
            if n.water || (m.age % 10 == 0 && rain(t)) {
                dmg[3] = (1.0, "drowning");
            }
        }
    }
    // 足の下のマグマ（体の真ん中の下のマス）
    if m.on_ground && !m.fireproof() && m.pos[1] - m.pos[1].floor() < 0.06 {
        let q = [m.pos[0].floor() as i32, (m.pos[1] - 0.05).floor() as i32, m.pos[2].floor() as i32];
        if matches!(t.kind(sh, q), Some(Kind::Magma)) {
            dmg[4] = (1.0, "magma");
        }
    }
    // 体の箱がかかるマス: ベリー・ウィザーローズ・粉雪。大きいモブは足もとの段だけ
    let (mut berry, mut rose, mut snow) = (false, false, false);
    let hw = (w * 0.5 - 0.01).max(0.0).min(1.5);
    let y0 = (m.pos[1] + 0.01).floor() as i32;
    let y1 = (m.pos[1] + (h - 0.01).min(1.0)).floor() as i32;
    for x in (m.pos[0] - hw).floor() as i32..=(m.pos[0] + hw).floor() as i32 {
        for z in (m.pos[2] - hw).floor() as i32..=(m.pos[2] + hw).floor() as i32 {
            for y in y0..=y1 {
                let b = t.block(sh, [x, y, z]);
                if b == sh.air {
                    continue;
                }
                match sh.body.kinds.get(&b) {
                    Some(Kind::SweetBerry(g)) => berry |= *g > 0,
                    Some(Kind::WitherRose) => rose = true,
                    None => snow |= sh.blocks.by_hash(b).is_some_and(|x| x.name == "minecraft:powder_snow"),
                    _ => {}
                }
            }
        }
    }
    // ベリー: 前の tick から残っている横の速さがある時だけ（茂みの中では動くたびに速さが 0 に戻る）。だから、歩いて入った時・飛ばされた時に 1 回傷つき、
    // 茂みの中を歩いて出る間は傷つかない。BDS 1.26.70.3（12/23 bp/Karo1223MhS・MhI・MhA）: 茂みの中に出した牛・豚・村人など 7 種は、
    // 20〜35 tick 歩いて出ても傷 0。外から押すと 0.008 の動きでも傷。羊は 1 回入るごとに 1。
    // 前は位置の差で見ていて、中を歩く間 10 tick ごとに傷つき、馬・ゴーレムが BDS の何倍も傷を受けた
    if berry && !matches!(id, "fox" | "bee") && (n.vel[0].abs() >= 0.003 || n.vel[2].abs() >= 0.003) {
        dmg[5] = (1.0, "contact");
    }
    // エンドクリスタルはウィザーローズでは爆発しない（BDS 1.26.70.3 12/24 bp/KaroFw1。前は触れた tick に爆発した）
    if rose && id != "ender_crystal" && !more::immune(m, fx::WITHER) {
        dmg[6] = (1.0, "wither");
        if !m.effects.has(fx::WITHER) || m.age % 20 == 0 {
            m.add_effect(fx::WITHER, 0, 40, true, out);
        }
    }
    let mut hurt = false;
    if snow && !snow_immune(m, id) && m.fire_ticks <= 0 {
        m.env.snow = (m.env.snow + 1).min(SNOW_FULL);
    } else {
        m.env.snow = m.env.snow.saturating_sub(2);
    }
    if m.env.snow >= SNOW_FULL && m.age % 40 == 0 {
        hurt |= m.hurt(if snow_weak(id) { 5.0 } else { 1.0 }, &hit("freezing"), out) > 0.0;
    }
    for (x, cause) in dmg {
        if x > 0.0 && m.health > 0.0 {
            let got = m.hurt(x, &hit(cause), out) > 0.0;
            hurt |= got;
            // 近くに人がいない間は数えない（人が戻ってからアドオンが連れ戻す）
            if cause == "void" && !vanilla && !got && m.env.void_left > 0 && m.near2 < 256.0 * 256.0 {
                m.env.void_left = m.env.void_left.saturating_add(10);
            }
        }
    }
    hurt && m.health <= 0.0
}

/// 奈落の床に残ったままの、傷を断る独自モブ（VOID_LEFT）。倒れたことにはせず、−128 で消えていたときと同じに消す
pub(super) fn left_in_void(m: &Mob) -> bool {
    m.env.void_left >= VOID_LEFT
}

/// 奈落の底で消す高さ（中で持つ位置 = 通信の位置）。
/// 乗り物・防具立て・NPC・エンドクリスタルは、落ちている物や矢と同じく下限の 16 マス下（terrain_gen::in_void と同じ高さ）で、傷も出来事もなく消える。
/// BDS 1.26.70.3 で 0.05 刻みに測った（12/24）: 箱の底が、トロッコは 16.3 下・ボートは 16.35 下・防具立てと NPC とクリスタルは 16 下で残り、
/// その 0.05 下で次の tick に消えた。通信の位置（トロッコ +0.35・ボート +0.375）で見ると同じ高さになる。
/// ほかのモブは床（下限の 40 マス下。physics.rs の collect）の上で傷が続いて倒れる。ここは、床を抜けたとき（床より下へ置かれた・当たり判定の無い独自モブ）の
/// 保険で、床の 24 マス下（下限が −64 より低くなければ、今までどおり −128）
pub(super) fn gone_y(d: &defs::MobDef, dim: i32) -> f32 {
    if matches!(d.brain, defs::Brain::Vehicle | defs::Brain::Stand) || d.id == super::npc::ID || d.id == "minecraft:ender_crystal" {
        return (crate::world::terrain_gen::y_range(dim).0 - 16) as f32;
    }
    (crate::world::terrain_gen::void_floor(dim) - 24.0).min(-128.0)
}

fn hit(cause: &'static str) -> Hit {
    Hit { player: None, fire: false, from: None, kb: 0.0, cause }
}

/// 陸で息ができないモブ（目が水の外でも毎 tick 見る）
fn is_fish(d: &defs::MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:cod" | "minecraft:glow_squid" | "minecraft:nautilus" | "minecraft:pufferfish" | "minecraft:salmon" | "minecraft:squid" | "minecraft:tropicalfish" | "minecraft:tadpole")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::entities::Entities;

    /// 奈落: 足もとが下限の 16 マス下より下で 4（地上 −80・ネザーとエンド −16。BDS 1.26.70.3 の牛）。消すのは、倒れる間を残した下
    #[test]
    fn void_hurts_from_16_below() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let cow = super::super::tables().find("minecraft:cow").unwrap();
        for (d, y) in [(0, -80.0f32), (1, -16.0), (2, -16.0)] {
            let _dim = crate::game::dim::enter(d);
            for (feet, hurt) in [(y, 0.0), (y - 0.05, 4.0), (y - 24.0, 4.0)] {
                let (mut ents, mut out) = (Entities::default(), Outbox::new());
                let rid = ents.mobs.spawn(&sh, cow, [0.5, feet, 0.5], 0.0, true);
                let m = ents.mobs.list.get_mut(&rid).unwrap();
                let before = m.health;
                let n = Near { vel: [0.0; 3], water: false, raining: false };
                tick(m, &mut physics::Terrain::default(), &sh, &n, &mut out);
                assert_eq!(before - m.health, hurt, "次元 {d}・足もと {feet}");
                assert!(gone_y(m.def(), d) <= y - 48.0);
            }
        }
        assert_eq!(gone_y(&super::super::tables().defs[cow], 0), -128.0);
        // エンドクリスタルは、奈落で傷つかずに消える
        let (mut ents, mut out) = (Entities::default(), Outbox::new());
        let rid = ents.mobs.spawn(&sh, super::super::tables().find("minecraft:ender_crystal").unwrap(), [0.5, -80.05, 0.5], 0.0, true);
        let m = ents.mobs.list.get_mut(&rid).unwrap();
        let before = m.health;
        assert!(!tick(m, &mut physics::Terrain::default(), &sh, &Near { vel: [0.0; 3], water: false, raining: false }, &mut out));
        assert_eq!(m.health, before);
        // 乗り物・防具立て・NPC・エンドクリスタルは 16 マス下で消える
        for id in ["minecraft:minecart", "minecraft:chest_boat", "minecraft:armor_stand", "minecraft:npc", "minecraft:ender_crystal"] {
            let k = super::super::tables().find(id).unwrap();
            assert_eq!([0, 1, 2].map(|d| gone_y(&super::super::tables().defs[k], d)), [-80.0, -16.0, -16.0], "{id}");
        }
    }

    /// 奈落へ落ちたモブは床（下限の 40 マス下）で止まり、傷が続いて倒れる。床に着いた落下の傷は無い（BDS 1.26.70.3: 牛は 3 回目で、床の上で倒れた）
    #[test]
    fn dies_on_the_void_floor() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let cow = super::super::tables().find("minecraft:cow").unwrap();
        for d in [0, 1, 2] {
            let _dim = crate::game::dim::enter(d);
            sh.ws.ticking_chunks[crate::game::dim::idx(d)].write().unwrap().insert((0, 0));
            let floor = crate::world::terrain_gen::void_floor(d);
            let (mut ents, mut sessions, mut out) = (Entities::default(), std::collections::HashMap::new(), Outbox::new());
            let rid = ents.mobs.spawn(&sh, cow, [8.5, floor + 34.5, 8.5], 0.0, true);
            let mut seen: Vec<(f32, f32)> = vec![];
            for _ in 0..120 {
                super::super::tick(&mut ents, &sh, &mut sessions, &mut out);
                let Some(m) = ents.mobs.list.get(&rid).filter(|m| m.dead.is_none()) else { break };
                seen.push((m.pos[1], m.health));
            }
            assert!(seen.len() < 100, "次元 {d}: 倒れない {:?}", seen.last());
            assert!((seen.last().unwrap().0 - floor).abs() < 1e-3 && seen.iter().all(|s| s.0 > floor - 1e-3), "次元 {d}: 床で止まらない {:?}", seen.last());
            let mut hp: Vec<f32> = seen.iter().map(|s| s.1).collect();
            hp.dedup();
            assert_eq!(hp, [10.0, 6.0, 2.0], "次元 {d}");
        }
    }

    /// アドオンの独自モブも奈落で 10 tick ごとに 4。damage_sensor で全部断る物は傷つかない（BDS 1.26.70.3 12/24）
    #[test]
    fn custom_mobs_are_hurt_in_the_void() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let pig = super::super::tables().find("minecraft:pig").unwrap();
        for (sensor, want) in [("", 10), (r#","minecraft:damage_sensor":{"triggers":[{"cause":"all","deals_damage":false}]}"#, 0)] {
            let j: serde_json::Value = serde_json::from_str(&format!(
                r#"{{"minecraft:entity":{{"description":{{"identifier":"t:v"}},"components":{{"minecraft:health":{{"value":40,"max":40}},"minecraft:physics":{{}}{sensor}}}}}}}"#
            ))
            .unwrap();
            let def: &'static defs::MobDef = Box::leak(Box::new(super::super::custom::build(&crate::game::addon_entities::parse_entity(&j).unwrap(), 0, &[])));
            let (mut ents, mut out) = (Entities::default(), Outbox::new());
            let rid = ents.mobs.spawn(&sh, pig, [0.5, -104.0, 0.5], 0.0, true);
            let m = ents.mobs.list.get_mut(&rid).unwrap();
            m.stats = def;
            m.health = 40.0;
            let n = Near { vel: [0.0; 3], water: false, raining: false };
            let mut hits = 0;
            for _ in 0..100 {
                m.age += 1;
                let before = m.health;
                tick(m, &mut physics::Terrain::default(), &sh, &n, &mut out);
                hits += (m.health < before) as i32;
            }
            assert_eq!((hits, m.health), (want, 40.0 - 4.0 * want as f32), "{sensor}");
            assert_eq!(gone_y(def, 0), -128.0);
        }
    }

    /// 傷を断る独自モブは、床に着いてから人の近くで 600 tick 残ったら消す（跳ね続けていても）。連れ戻されたら数え直し、人がいない間と、
    /// 床に着いていない物（浮いている物）は数えない
    #[test]
    fn refusing_mobs_leave_the_void_floor() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let pig = super::super::tables().find("minecraft:pig").unwrap();
        let j = serde_json::json!({"minecraft:entity": {"description": {"identifier": "t:v"}, "components": {
            "minecraft:health": {"value": 40, "max": 40}, "minecraft:physics": {},
            "minecraft:damage_sensor": {"triggers": [{"cause": "all", "deals_damage": false}]}}}});
        let def: &'static defs::MobDef = Box::leak(Box::new(super::super::custom::build(&crate::game::addon_entities::parse_entity(&j).unwrap(), 0, &[])));
        let (mut ents, mut out) = (Entities::default(), Outbox::new());
        let rid = ents.mobs.spawn(&sh, pig, [0.5, -104.0, 0.5], 0.0, true);
        let m = ents.mobs.list.get_mut(&rid).unwrap();
        m.stats = def;
        let n = Near { vel: [0.0; 3], water: false, raining: false };
        // (高さ, 床に立っている, いちばん近い人までの 2 乗, tick) を続けて流して、消すことになったか
        let mut run = |y: f32, ground: bool, near2: f32, ticks: u32| {
            (m.pos[1], m.on_ground, m.near2) = (y, ground, near2);
            for _ in 0..ticks {
                m.age += 1;
                tick(m, &mut physics::Terrain::default(), &sh, &n, &mut out);
            }
            left_in_void(m)
        };
        assert!(!run(-104.0, true, 100.0, 580));
        assert!(!run(-47.0, true, 100.0, 1), "連れ戻された");
        assert!(!run(-104.0, true, 100.0, 580), "数え直す");
        assert!(run(-104.0, true, 100.0, 30));
        assert!(!run(64.0, true, 100.0, 1));
        assert!(!run(-104.0, true, f32::MAX, 2000), "人がいない");
        assert!(!run(64.0, true, 100.0, 1));
        assert!(!run(-90.0, false, 100.0, 2000), "浮いている");
        // 上にいる人を追って跳ね続ける敵（床に立っているのは 12 tick に 1 度だけ）
        let mut hops = 0;
        while !{ run(-104.0, true, 100.0, 1); run(-102.9, false, 100.0, 11) } {
            hops += 1;
            assert!(hops < 60, "跳ねる敵が消えない");
        }
        assert!((580..=620).contains(&(hops * 12)), "{hops}");
    }
}
