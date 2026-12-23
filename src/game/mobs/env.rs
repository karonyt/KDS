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
}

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
        "" | "blaze" | "cod" | "copper_golem" | "creaking" | "glow_squid" | "iron_golem" | "nautilus" | "pufferfish" | "salmon" | "squid" | "strider" | "tadpole" | "tropicalfish" | "vex"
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

/// 1 体の 1 tick。体力が尽きたら true
pub(super) fn tick(m: &mut Mob, t: &mut physics::Terrain, sh: &Shared, n: &Near, out: &mut Outbox) -> bool {
    let d: &'static defs::MobDef = m.def();
    if d.vehicle.is_some() || m.stand.is_some() || m.hang.is_some() || m.dead.is_some() || m.health <= 0.0 || m.boss || d.id == super::npc::ID {
        return false;
    }
    let vanilla = d.custom.is_none();
    let id = d.id.strip_prefix("minecraft:").unwrap_or(&d.id);
    let (w, h) = m.size();
    let mut dmg: [(f32, &'static str); 7] = [(0.0, ""); 7];
    // 奈落（下端 − 40 より下）。独自モブは今までどおり −128 で消えるだけ
    if vanilla && m.pos[1] < (crate::world::terrain_gen::y_cur().0 - 40) as f32 {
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
    if m.on_ground && !d.fire_immune && m.pos[1] - m.pos[1].floor() < 0.06 {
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
    if rose && !more::immune(m, fx::WITHER) {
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
            hurt |= m.hurt(x, &hit(cause), out) > 0.0;
        }
    }
    hurt && m.health <= 0.0
}

fn hit(cause: &'static str) -> Hit {
    Hit { player: None, fire: false, from: None, kb: 0.0, cause }
}

/// 陸で息ができないモブ（目が水の外でも毎 tick 見る）
fn is_fish(d: &defs::MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:cod" | "minecraft:glow_squid" | "minecraft:nautilus" | "minecraft:pufferfish" | "minecraft:salmon" | "minecraft:squid" | "minecraft:tropicalfish" | "minecraft:tadpole")
}
