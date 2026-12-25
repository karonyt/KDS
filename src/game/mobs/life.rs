//! 動物の暮らし: 繁殖（恋をする・相手を探す・子を産む）・子供の成長・親に付いて行く・リード・
//! 触ったときの動き（毛刈り・乳しぼり・きのこシチュー・染める・名札・鞍・餌・飼い慣らし）。
//! 値は BDS の entities/*.json（minecraft:breedable・ageable・tempt・tameable。tools/mobs-from-bp.py）。
//!
//! BDS と同じ数:
//! - 恋は 30 秒（600 tick）、8 ブロック以内の相手へ歩き、届けば子を産む。親は 60 秒（1200 tick）繁殖できない。経験値 1〜7。
//! - 子供は ageable の duration 秒（1200 = 20 分）で大人。餌を食べると残りの growth（既定 10%）だけ早まる。
//! - 子供は 20 tick ごとに親（いなければ近くの同じ種類の大人）を探し、3 ブロックより離れたら付いて行く。

use super::newmob::Special;
use super::{defs, mob_sound, said, send_to, Mob, Mobs};
use crate::game::entities::Entities;
use crate::game::inventory::Inv;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;

pub const LOVE_TICKS: i32 = 600;
/// 次に餌を食べられるまで: 60 秒（breedable の breed_cooldown の既定。BDS 1.26.70.3: 100 tick に子が生まれ、1320 tick に再び食べた。
/// 牛・豚・羊・鶏・ヤギ・キツネ・ハチ・ストライダー・アルマジロで同じ。12/22 まで Java の 5 分 = 6000 にしていた）
pub const BREED_COOLDOWN: i32 = 1200;

const DYES: [&str; 16] = [
    "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
];

/// 染料の名前 → 羊の色（0 白〜15 黒）。古い minecraft:dye の meta は 15 - 色（ink_sac=0 黒・bone_meal=15 白）。
pub fn dye_colour(name: &str, meta: u32) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    if let Some(c) = n.strip_suffix("_dye") {
        return DYES.iter().position(|d| *d == c).map(|i| i as i32);
    }
    match n {
        "ink_sac" => Some(15),
        "bone_meal" => Some(0),
        "lapis_lazuli" => Some(11),
        "cocoa_beans" => Some(12),
        "dye" => Some(15 - (meta as i32 & 15)),
        _ => None,
    }
}

/// 親に付いて行く子と、その速さ（行動パック 1.26.66 の behavior.follow_parent の speed_multiplier）。ほかの子（ネコ・ヤマネコ・オオカミ・カメ・
/// スニッファー・オタマジャクシなど）には、この振る舞いが無い。前は動物の子の全部が 1.1 倍で付いて行き、ミツバチ・ホグリン・イルカ・
/// ウーパールーパーの子は付いて行かなかった
fn follows_parent(id: &str) -> Option<f32> {
    Some(match id.strip_prefix("minecraft:")? {
        "goat" | "hoglin" | "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "llama" | "trader_llama" => 1.0,
        "cow" | "mooshroom" | "sheep" | "pig" | "chicken" | "rabbit" | "fox" | "panda" | "strider" | "bee" | "axolotl" | "dolphin" => 1.1,
        "armadillo" | "polar_bear" => 1.25,
        "camel" => 2.5,
        _ => return None,
    })
}

/// 湧いた羊の毛の色（sheep.json の entity_spawned: 寒い所は cold_color・暑い所は warm_color・ほかは temperate_color）。
/// 100000 のうち 81836 がその土地の色、5000 ずつ 3 色、3000 が 1 色、164 が桃色。12/25 までの KDS は、どこでも白だけだった。
/// tags = その場所のバイオームのタグ、r = 0〜1
pub(super) fn sheep_colour(tags: &[String], r: f32) -> i32 {
    const WHITE: i32 = 0;
    const PINK: i32 = 6;
    const GRAY: i32 = 7;
    const LIGHT_GRAY: i32 = 8;
    const BROWN: i32 = 12;
    const BLACK: i32 = 15;
    let has = |t: &str| tags.iter().any(|x| x == t);
    let (most, some, few) = if has("spawns_cold_variant_farm_animals") {
        (BLACK, [LIGHT_GRAY, GRAY, WHITE], BROWN)
    } else if has("spawns_warm_variant_farm_animals") {
        (BROWN, [GRAY, LIGHT_GRAY, WHITE], BLACK)
    } else {
        (WHITE, [BLACK, LIGHT_GRAY, GRAY], BROWN)
    };
    match (r * 100_000.0) as u32 {
        0..=163 => PINK,
        164..=3_163 => few,
        n @ 3_164..=18_163 => some[((n - 3_164) / 5_000) as usize],
        _ => most,
    }
}

/// 親 2 体の色から子の色（combine_parent_colors。羊の毛と、狼・猫の首輪）: 2 つの染料から別の染料を作れる組なら混ざった色、
/// ほかは親のどちらか。統合版も 1.21.60 から混ざる（minecraft.wiki の Sheep・Wolf・Cat。組は bp/recipes の、2 つで作る染料と同じ）。
/// 12/25 までの KDS は、いつも親のどちらかの色だった
pub(super) fn child_colour(a: i32, b: i32, first: bool) -> i32 {
    const MIX: [(i32, i32, i32); 9] = [
        (0, 7, 8),    // 白・灰 → 薄灰
        (0, 15, 7),   // 白・黒 → 灰
        (0, 14, 6),   // 白・赤 → 桃
        (0, 13, 5),   // 白・緑 → 黄緑
        (0, 11, 3),   // 白・青 → 空色
        (14, 4, 1),   // 赤・黄 → 橙
        (14, 11, 10), // 赤・青 → 紫
        (13, 11, 9),  // 緑・青 → 青緑
        (10, 6, 2),   // 紫・桃 → 赤紫
    ];
    let mixed = MIX.iter().find(|m| (m.0, m.1) == (a, b) || (m.0, m.1) == (b, a)).map(|m| m.2);
    mixed.unwrap_or(if first { a } else { b })
}

impl Mob {
    pub fn is_baby(&self) -> bool {
        self.baby_ticks > 0
    }
    /// 大きさ（子供は ageable の scale）
    pub fn scale(&self) -> f32 {
        // オタマジャクシは育つ間も小さくしない（ageable だけで is_baby ではない）
        if self.is_baby() && self.def().special != super::newmob::Special::Tadpole {
            self.def().baby.as_ref().map(|b| b.scale).unwrap_or(0.5)
        } else {
            self.size_k
        }
    }
    /// 子供・村人の職業で変わる family（足す物・除く物）。定義の family は大人のもの（component_groups の type_family。
    /// BDS 1.26.70.3 の getTypeFamilies と同じ 12/22）
    fn family_delta(&self) -> (&'static [&'static str], &'static [&'static str]) {
        const OLD: [&[&str]; 5] = [&["peasant"], &[], &["priest", "cleric"], &["blacksmith"], &["artisan"]];
        const JOB: [&[&str]; 15] = [
            &["peasant", "unskilled"],
            &["peasant", "farmer"],
            &["peasant", "fisherman"],
            &["peasant", "shepherd"],
            &["peasant", "fletcher"],
            &["librarian"],
            &["cartographer"],
            &["priest", "cleric"],
            &["blacksmith", "armorer"],
            &["blacksmith", "weaponsmith"],
            &["blacksmith", "toolsmith"],
            &["artisan", "butcher"],
            &["artisan", "leatherworker"],
            &["artisan", "stone_mason"],
            &["peasant", "nitwit"],
        ];
        let baby = self.is_baby();
        match (self.def().id.strip_prefix("minecraft:").unwrap_or(""), baby) {
            ("villager_v2", true) => (&[], &[]),
            ("villager_v2", false) => (JOB.get(self.variant.max(0) as usize).copied().unwrap_or(&[]), &[]),
            // 職業ゾンビ村人は職業の名前だけ（peasant・blacksmith などのまとまりは付かない）
            ("zombie_villager_v2", false) => (JOB.get(self.variant.max(0) as usize).map_or(&[][..], |j| &j[j.len() - 1..]), &[]),
            ("villager", _) => (OLD.get(self.variant.max(0) as usize).copied().unwrap_or(&[]), &[]),
            ("hoglin", true) => (&["hoglin_baby"], &["hoglin_adult", "hoglin_huntable"]),
            ("zoglin", true) => (&["zoglin_baby"], &["zoglin_adult"]),
            ("strider", false) => (&["strider_adult"], &["strider_baby"]),
            ("strider", true) => (&["strider_baby"], &["strider_adult"]),
            ("turtle", true) => (&["baby_turtle"], &[]),
            ("piglin", true) => (&["baby_piglin"], &["piglin_hunter"]),
            ("frostbite" | "zombie" | "husk" | "drowned" | "zombie_villager_v2", true) => (&["baby_undead"], &[]),
            ("zombie_pigman", true) => (&["baby_undead", "baby_zombie_pigman"], &["zombie_pigman"]),
            _ => (&[], &[]),
        }
    }
    pub fn has_family(&self, f: &str) -> bool {
        let (add, del) = self.family_delta();
        add.contains(&f) || (!del.contains(&f) && self.def().families.iter().any(|x| x == f))
    }
    pub fn families(&self) -> Vec<String> {
        let (add, del) = self.family_delta();
        let mut v: Vec<String> = self.def().families.iter().filter(|x| !del.contains(&x.as_str()) && !add.contains(&x.as_str())).cloned().collect();
        v.extend(add.iter().map(|x| x.to_string()));
        v
    }
    /// ScriptAPI の minecraft:movement に見せる、その種類の速さ（KDS の歩きの速さと違うもの。BDS 1.26.70.3 で測った 12/22）
    pub fn shown_speed(&self) -> f32 {
        let d = self.def();
        match (d.id.strip_prefix("minecraft:").unwrap_or(""), self.variant) {
            ("slime", 1) => 0.3,
            ("slime", 2) => 0.4,
            ("slime", _) => 0.6,
            ("magma_cube", 1) => 0.6,
            ("magma_cube", 2) => 0.66,
            ("magma_cube", _) => 0.75,
            ("sulfur_cube", 1) => 0.3,
            ("sulfur_cube", _) => 0.4,
            ("wither", _) => 0.0,
            ("frostbite", _) if self.is_baby() => 0.35,
            ("piglin", _) if self.is_baby() => 0.42,
            // 馬の仲間は個体の値
            _ if d.speed_range.is_some() => self.move_speed.unwrap_or(d.speed),
            _ => d.speed,
        }
    }
    /// 体の箱（幅・高さ。scale を掛ける前。子供は子供の箱）
    pub fn raw_size(&self) -> (f32, f32) {
        let d = self.def();
        if self.variant == 1 && d.special == super::newmob::Special::SulfurCube {
            return (0.49, 0.49);
        }
        // 座っているラクダは低い（camel.rs）
        let low = super::camel::low(self);
        if self.is_baby() && d.special != super::newmob::Special::Tadpole {
            if let Some(b) = d.baby.as_ref().and_then(|b| b.size) {
                return (b.0, low.unwrap_or(b.1));
            }
        }
        (d.width, low.unwrap_or(d.height))
    }
    /// 本当の体の箱（幅・高さ）。バニラの大人と独自モブは定義の scale も掛ける
    /// （BDS 1.26.70.3 の getAABB: 大人のネコ 0.48×0.56・ウサギ 0.49×0.6・ウィザースケルトン 0.86×2.41・子供は子供の scale だけ 12/22）
    pub fn size(&self) -> (f32, f32) {
        let d = self.def();
        let (w, h) = self.raw_size();
        let s = if d.scale > 0.0 { d.scale } else { 1.0 };
        let k = if d.custom.is_none() && self.is_baby() { self.scale() } else { self.scale() * s };
        (w * k, h * k)
    }
}

/// 毎 tick の数え（動かしているモブだけ。mod.rs の tick から）。
pub fn per_tick(m: &mut Mob, out: &mut Outbox) {
    if m.baby_ticks > 0 {
        m.baby_ticks -= 1;
        if m.baby_ticks == 0 {
            // 大人になった
            m.parent = None;
            m.ai.follow = None;
            m.meta_dirty = true;
            send_to(out, &m.viewers, &pk::actor_event(m.rid, 76, 0));
            super::newmob::grew_up(m);
        }
    }
    if m.love > 0 {
        m.love -= 1;
        // ハートの粒（BDS も恋の間ときどき出す）
        // 村人は 1 tick に約 1/35（BDS 1.26.70.3 12/23・par/OpVc: 2 人で 13 秒に 15 回）
        if if m.vl.is_some() { m.love % 35 == (m.rid % 35) as i32 } else { m.love % 20 == 0 } {
            send_to(out, &m.viewers, &pk::actor_event(m.rid, 21, 0));
        }
        if m.love == 0 {
            m.mate_t = 0;
            m.ai.mate = None;
            m.ai.goal = None;
            m.meta_dirty = true;
        }
    }
    if m.breed_cd > 0 {
        m.breed_cd -= 1;
    }
}

/// 繁殖・親を追う・リード（Mobs の tick の終わりに 1 回。恋をしている・子供・つながれているモブだけを見る）。
pub fn tick(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let now = m.tick;
    // 恋をしているモブ（相手探しは 10 tick ごと）
    let lovers: Vec<(u64, usize, [f32; 3], i32)> = m.list.values().filter(|x| x.love > 0 && x.dead.is_none() && x.rider.is_none()).map(|x| (x.rid, x.def, x.pos, x.dim)).collect();
    if lovers.len() >= 2 {
        let mut used = std::collections::HashSet::new();
        for &(a, da, pa, dm) in &lovers {
            if used.contains(&a) {
                continue;
            }
            let def_a = &super::tables().defs[da];
            let Some(br) = def_a.breed.as_ref() else { continue };
            // いちばん近い、組める相手（8 ブロック以内）
            let mut best: Option<(u64, f32)> = None;
            for &(b, db, pb, dmb) in &lovers {
                // 相手は同じ次元だけ
                if b == a || used.contains(&b) || dmb != dm {
                    continue;
                }
                let def_b = &super::tables().defs[db];
                if db != da && !br.with.iter().any(|w| *w == def_b.id) {
                    continue;
                }
                let d2: f32 = (0..3).map(|i| (pa[i] - pb[i]).powi(2)).sum();
                if d2 < 64.0 && best.is_none_or(|x| d2 < x.1) {
                    best = Some((b, d2));
                }
            }
            let Some((b, d2)) = best else {
                if let Some(x) = m.list.get_mut(&a) {
                    x.mate_t = 0;
                }
                continue;
            };
            // 相手が決まってから 60 tick たち、2.75 ブロックまで寄っていれば子ができる（Java の BreedGoal: loveTime が 60 で
            // 距離² < 9）。BDS 1.26.70.3 で隣の豚 2 頭に続けて餌をやると、2 頭目から約 3 秒後に子が出た（12/18）。
            // 前はすぐ生まれ、寄って見つめ合う間が無く繁殖したか分かりにくかった（12/18 #1545 資源2）。
            // 距離: BDS で動けなくした（slowness 255）豚 2 頭で測ると、2.5 は生まれ 2.9 は生まれない（12/14）。
            // 前は 2 で、体の幅が 1.9 のスニッファーは押し合って 2.4 で止まり、恋のまま子が生まれなかった（12/14 運営）
            let t = m.list.get_mut(&a).map(|x| {
                x.mate_t += 1;
                x.mate_t
            }).unwrap_or(0);
            // 壁・ガラス・柵・閉じたフェンスゲート・飛び越えられない穴をはさんだ 2 頭では生まれない（can_meet。10 tick に 1 回だけ見る）
            let near = d2 < 2.75 * 2.75;
            let met = near && t >= 60 && (t == 60 || (now + a) % 10 == 0) && can_meet(m, shared, a, b);
            if met {
                used.insert(a);
                used.insert(b);
                breed(m, shared, ents, sessions, out, rng, a, b);
            } else if (!near || t > 60) && (now + a) % 10 == 0 {
                let pb = m.list[&b].pos;
                let pa2 = m.list[&a].pos;
                for (x, to) in [(a, pb), (b, pa2)] {
                    if let Some(mb) = m.list.get_mut(&x) {
                        mb.ai.mate = Some(if x == a { b } else { a });
                        mb.ai.goal = Some((to, 1.0));
                        mb.ai.path.clear();
                    }
                }
            }
        }
    }
    // 子は親に付いて行く（20 tick ごと）: 3〜16 離れた親へ。親がいなければ、横 8・高さ 4 の中でいちばん近い、同じ種類の大人
    // （Java の FollowParentGoal の数。行動パックの独自モブの custom_move.rs と同じ）
    if now % 20 == 7 {
        let babies: Vec<(u64, f32)> = m.list.values().filter(|x| x.is_baby() && x.dead.is_none() && x.def().custom.is_none()).filter_map(|x| Some((x.rid, follows_parent(&x.def().id)?))).collect();
        for (rid, speed) in babies {
            let b = &m.list[&rid];
            let (def, dim, pos, on) = (b.def, b.dim, b.pos, b.ai.follow.is_some());
            let off = |p: [f32; 3]| (0..3).map(|i| (p[i] - pos[i]).powi(2)).sum::<f32>();
            let near = |p: [f32; 3]| (p[0] - pos[0]).abs() <= 8.0 && (p[1] - pos[1]).abs() <= 4.0 && (p[2] - pos[2]).abs() <= 8.0;
            let to = b.parent.and_then(|p| m.list.get(&p)).filter(|p| p.dead.is_none() && p.dim == dim && off(p.pos) <= 256.0).map(|p| p.pos).or_else(|| {
                let grown = m.list.values().filter(|x| x.def == def && x.dim == dim && !x.is_baby() && x.dead.is_none());
                grown.map(|x| x.pos).filter(|&p| on || near(p)).min_by(|a, b| off(*a).total_cmp(&off(*b)))
            });
            let to = to.filter(|&p| (9.0..=256.0).contains(&off(p)));
            let b = m.list.get_mut(&rid).unwrap();
            b.ai.follow = to;
            if let Some(p) = to.filter(|_| b.ai.panic_until <= b.age && b.ai.tempted.is_none() && b.ai.target.is_none()) {
                b.ai.goal = Some((p, speed));
            }
        }
        follow_mob(m, sessions);
    }
    // リード: 持っている人へ引く（4 ブロックより離れたら歩く、12 ブロックで切れる）。
    // ボートは毎 tick（pull_vehicle）、ほかは 5 tick ごと
    let leashed: Vec<u64> = m.list.values().filter(|x| x.leash.is_some() && (now % 5 == 0 || x.def().vehicle.is_some())).map(|x| x.rid).collect();
    for rid in leashed {
        let mb = m.list.get_mut(&rid).unwrap();
        let (holder, _) = mb.leash.unwrap();
        let Some(s) = sessions.get(&holder).filter(|s| !s.dead) else {
            if unleash(mb, out) {
                let c = mb.center();
                drop_lead(ents, shared, sessions, out, c);
            }
            continue;
        };
        let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
        // 切れる長さは体の箱の真ん中どうしで 12（ハッピーガスト 16）。BDS 1.21.90 から（前は足もとどうしで 10）
        // 出典: minecraft.wiki「Lead」・Bedrock 1.21.90 の更新内容（"leash break distance 12 blocks … measured from the center of collision boxes"）
        let hc = [feet[0], feet[1] + 0.9, feet[2]];
        let mc = box_center(mb);
        let d = [hc[0] - mc[0], hc[1] - mc[1], hc[2] - mc[2]];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if dist > break_distance(mb) {
            // 離れすぎて切れる（BDS 1.26.70.3: LeashDestroyed 1・音 lead.break・リードを落とす）
            if unleash_why(mb, out, 1) {
                send_to(out, &mb.viewers, &mob_sound("lead.break", mb.center(), ""));
                let c = lead_drop_at(mb);
                drop_lead(ents, shared, sessions, out, c);
            }
            continue;
        }
        if mb.def().vehicle.is_some() {
            pull_vehicle(mb, d, dist);
            continue;
        }
        let d2: f32 = (0..3).map(|i| (feet[i] - mb.pos[i]).powi(2)).sum();
        if d2 > 4.0 * 4.0 {
            let (dx, dz) = (feet[0] - mb.pos[0], feet[2] - mb.pos[2]);
            let l = (dx * dx + dz * dz).sqrt().max(0.01);
            // 引っぱる（歩くより強く）
            mb.vel[0] = dx / l * 0.25;
            mb.vel[2] = dz / l * 0.25;
            mb.ai.goal = Some((feet, 1.2));
        }
    }
}

/// 体の箱の真ん中（ボート・トロッコは位置が底より高い: hull.rs の base_offset）
fn box_center(mb: &Mob) -> [f32; 3] {
    [mb.pos[0], mb.pos[1] - super::hull::base_offset(mb.def()) + mb.size().1 / 2.0, mb.pos[2]]
}

/// 結び目から体の真ん中まで
pub(super) fn knot_span(mb: &Mob, knot: [f32; 3]) -> f32 {
    let c = box_center(mb);
    (0..3).map(|i| (c[i] - knot[i]).powi(2)).sum::<f32>().sqrt()
}

/// リードが切れる長さ（minecraft.wiki「Lead」: 12、ハッピーガストは 16）
pub(super) fn break_distance(mb: &Mob) -> f32 {
    if mb.def().id == "minecraft:happy_ghast" { 16.0 } else { 12.0 }
}

/// ボートをリードで引くときに張る長さ（体の真ん中どうし）。BDS 1.26.70.3 で測った（12/20 boat-1218 bl-*.log）:
/// 平らな地面で人が 1 秒に 0.9 ブロック歩くと、ボートは横に 4.7〜4.8 ブロック後ろ（真ん中どうしで約 5.1）を付いてくる。
/// 歩き出してもボートが動き出すのは同じくらい離れてから（行動パックの boat.json の leashable は soft 2・hard 4）
pub(super) const BOAT_TAUT: f32 = 5.0;
/// ここより離れて、ボートが壁で止まっているなら持ち上げる。BDS: 1 段の段差で止まったボートは、人が 7.2 ブロック離れた所から
/// 1 tick に約 0.018 ずつ浮き、2.75 秒で 1 段上がって越えた（bl-step.log）。wiki「Lead」の「リードでボートを水から引き上げられる（1.21.90）」も同じ動き
pub(super) const BOAT_LIFT: f32 = 7.2;
/// 1 tick に引ける速さの上限（BDS: 段差を越えた直後に 1 tick 3 ブロックほど跳ねて追いつく。KDS は 1 に抑える）
const BOAT_PULL_MAX: f32 = 1.0;

/// 空中でボートを支えるリードのばね（BDS 1.26.70.3 で測った。12/21 boat-1218 bl-up.log・bl-hang.log）。
/// 人がガラスを積んで真上へ 1 秒に約 1.7 ブロック上ると、ボートは地面を離れて付いてきた。
/// 人が 1 ブロック上がるたびに、次の tick から 1 tick に +0.22・0.21・0.18・0.15・0.11・0.07・0.02 と上がり、
/// 少し行き過ぎて（真ん中どうし 4.31）から −0.02〜−0.03 で戻り、真ん中どうし約 4.45〜4.5 で宙に止まった
/// （止まっている間は 1 tick ごとに ±0.007 揺れるだけで落ちない）。
/// 式は v' = (v − G)·DAMP + K·(d − L)·(人への向き)（d > L のときだけ）で、測った上がり方に合わせた
/// （上がり方の差は 1 tick に 0.01 ほど・止まる長さは 4.47）。行動パックの boat.json の leashable は
/// soft_distance 2・hard_distance 4（ばねの式は書かれていない）。wiki「Lead」にも式は無い
const SPRING_L: f32 = 4.3;
const SPRING_K: f32 = 0.15;
const SPRING_G: f32 = 0.04;
const SPRING_DAMP: f32 = 0.6;

/// リードで引かれたボート（乗り物）。前は牛などと同じく 5 tick ごとに 0.25 の速さと歩く行き先を入れるだけで、
/// 1 段の段差・岸で止まったまま、引き続けると 10 ブロックで切れた（12/20 運営「ボートがリードで引けない（すぐ何かにスタックする）」）。
/// 宙へは持ち上がらず、人が上へ行くと 1 tick に 0.02 ずつしか浮かずに落ちて、切れていた（12/21 運営「ボートをリードで引っ張ったとき空中に浮いてくれない」）。
/// 人が直に乗っているボートは引かない（minecraft.wiki「Lead」: "Boats are unaffected by leads if a player is a direct passenger"）
pub(super) fn pull_vehicle(mb: &mut Mob, d: [f32; 3], dist: f32) {
    let prev = mb.leash_prev;
    mb.leash_prev = mb.pos;
    mb.ai.goal = None;
    mb.ai.path.clear();
    mb.vel = pull_vel(mb.pos, prev, mb.vel, mb.rider_count() > 0, mb.on_ground, d, dist);
}

/// pull_vehicle の速さ（d: 乗り物の真ん中から持っている人の真ん中へ・dist: その長さ・prev: 前の tick の位置）
fn pull_vel(pos: [f32; 3], prev: [f32; 3], mut vel: [f32; 3], ridden: bool, on_ground: bool, d: [f32; 3], dist: f32) -> [f32; 3] {
    if ridden {
        return vel;
    }
    // 宙に浮いている・人が上にいて持ち上がる: ばね（前の tick に実際に動いた分を勢いにする）
    if dist > 0.01 {
        let moved = [pos[0] - prev[0], pos[1] - prev[1], pos[2] - prev[2]];
        let pull = SPRING_K * (dist - SPRING_L).max(0.0);
        let vy = (moved[1] - SPRING_G) * SPRING_DAMP + pull * d[1] / dist;
        // 地面からは、人が斜め上（30 度より上）にいて持ち上げる力が重さに勝つときだけ離れる
        // （平らな地面で引くときは、人の真ん中がボートの真ん中より 0.7 ほど高いだけ。そこは下の地面の引き方）
        if !on_ground || (vy > 0.0 && d[1] > dist * 0.5) {
            let mut v = [0.0; 3];
            for i in [0, 2] {
                v[i] = moved[i] * SPRING_DAMP + pull * d[i] / dist;
            }
            v[1] = vy;
            for x in v.iter_mut() {
                *x = x.clamp(-BOAT_PULL_MAX, BOAT_PULL_MAX);
            }
            // 宙のボートは止まって見えても落ちる（moved が 0 のままにしない）
            return v;
        }
    }
    if dist <= BOAT_TAUT {
        return vel;
    }
    let blocked = (pos[0] - prev[0]).abs() + (pos[2] - prev[2]).abs() < 0.01;
    let h = (d[0] * d[0] + d[2] * d[2]).sqrt();
    if h > 0.01 {
        let sp = (dist - BOAT_TAUT).min(BOAT_PULL_MAX);
        vel[0] = d[0] / h * sp;
        vel[2] = d[2] / h * sp;
    }
    // 壁（段差・岸）で止まっていて、持っている人が下にいないなら持ち上げる
    if dist > BOAT_LIFT && blocked && d[1] > -1.0 {
        vel[1] = vel[1].max(0.02);
    }
    vel
}

/// ハッピーガストの子が付いて行く相手（happy_ghast.json の follow_mob。人のほか）
const FRIENDS: [&str; 26] = [
    "armadillo", "bee", "camel", "cat", "chicken", "cow", "donkey", "fox", "goat", "happy_ghast", "horse", "skeleton_horse", "llama", "mule", "ocelot", "panda", "parrot",
    "pig", "polar_bear", "rabbit", "sheep", "sniffer", "strider", "villager", "villager_v2", "wolf",
];

/// ハッピーガストの子は、16 以内の人（いなければ大人の動物・村人）に 1.1 倍で、5 まで寄って付いて行く。家の範囲だけ（follow_mob）。
/// 20 tick ごとに選び直すのは KDS の決まり
fn follow_mob(m: &mut Mobs, sessions: &HashMap<ConnId, Session>) {
    let kids: Vec<(u64, i32, [f32; 3])> = m.list.values().filter(|x| x.def().special == Special::HappyGhast && x.is_baby() && x.dead.is_none()).map(|x| (x.rid, x.dim, x.pos)).collect();
    for (rid, dim, pos) in kids {
        let off = |p: [f32; 3]| super::ai::dist2(p, pos);
        let nearest = |a: &[f32; 3], b: &[f32; 3]| off(*a).total_cmp(&off(*b));
        let people = sessions.values().filter(|s| s.state == State::InGame && !s.dead && s.game_mode != 6 && s.dim == dim).map(|s| [s.position[0], s.position[1] - 1.62, s.position[2]]);
        let to = people.filter(|&p| off(p) <= 256.0).min_by(nearest).or_else(|| {
            let grown = m.list.values().filter(|x| x.dim == dim && x.dead.is_none() && !x.is_baby() && x.def().families.iter().any(|f| FRIENDS.contains(&f.as_str())));
            grown.map(|x| x.pos).filter(|&p| off(p) <= 256.0).min_by(nearest)
        });
        let b = m.list.get_mut(&rid).unwrap();
        b.ai.follow = to.filter(|&p| off(p) > 25.0 && super::fly::in_home(b, p));
        if let Some(p) = b.ai.follow.filter(|_| b.ai.panic_until <= b.age && b.ai.tempted.is_none() && b.leash.is_none() && b.knot.is_none()) {
            b.ai.goal = Some((p, 1.1));
        }
    }
}

/// リードを外す。つないでいたら true（呼んだ側がリードを落とす）。
pub fn unleash(mb: &mut Mob, out: &mut Outbox) -> bool {
    unleash_why(mb, out, 0)
}

/// リードを外す（why: BDS 1.26.70.3 の LeashDestroyed の data。0 = 外した・死んだ・消えた、1 = 離れすぎて切れた）
pub fn unleash_why(mb: &mut Mob, out: &mut Outbox, why: i32) -> bool {
    let player = mb.leash.take().is_some();
    let knot = mb.knot.take().is_some() | mb.knot_wait.take().is_some();
    if !player && !knot {
        return false;
    }
    mb.meta_dirty = true;
    super::fly::settle(mb); // on_unleashed
    send_to(out, &mb.viewers, &pk::actor_event(mb.rid, 63, why)); // LeashDestroyed
    true
}

/// リードを落とす所（BDS 1.26.70.3: モブの足元 + 1.125）
pub fn lead_drop_at(mb: &Mob) -> [f32; 3] {
    [mb.pos[0], mb.pos[1] + 1.125, mb.pos[2]]
}

/// リードでつなげるモブ（バニラの entities/*.json に minecraft:leashable がある 43 種。1.26.66）
pub const LEASHABLE: [&str; 43] = [
    "allay", "armadillo", "axolotl", "bee", "boat", "camel", "camel_husk", "cat", "chest_boat", "chicken", "copper_golem", "cow", "dolphin", "donkey", "fox", "frog", "glow_squid", "goat", "happy_ghast", "hoglin", "horse", "iron_golem", "llama", "mooshroom", "mule",
    "nautilus", "ocelot", "parrot", "pig", "polar_bear", "rabbit", "sheep", "skeleton_horse", "sniffer", "snow_golem", "squid", "strider", "sulfur_cube", "trader_llama", "wolf", "zoglin", "zombie_horse", "zombie_nautilus",
];

pub fn leashable(m: &Mob) -> bool {
    let d = m.def();
    if d.custom.is_some() {
        // 行動パックの独自モブは前のまま（動物の頭）
        return d.brain == defs::Brain::Animal;
    }
    d.id.strip_prefix("minecraft:").is_some_and(|n| LEASHABLE.contains(&n))
}

/// 触る文字（リードを持って触れる相手は action.interact.leash、自分がつないでいる相手は unleash）。held = 手に持っている物
pub fn leash_text(m: &Mob, id: ConnId, held: Option<&str>) -> Option<&'static str> {
    if m.leash.is_some_and(|l| l.0 == id) {
        return Some("action.interact.unleash");
    }
    if held == Some("minecraft:lead") && m.leash.is_none() && leashable(m) {
        return Some("action.interact.leash");
    }
    (m.knot.is_some() && knot_lets_go(m, held)).then_some("action.interact.unleash")
}

/// 柵に結んだモブが、触るだけで外れるか。ハサミは BDS と同じ。素手は BDS 1.26.70.3 では外れないが、KDS では外れる
/// （結び目が小さくて当てにくく「外れない」と言われた。12/21 資源2。minecraft.wiki「Lead」）。乗れるモブ・飼っているモブの素手は、
/// 乗る・座らせるのでリードは付いたまま
fn knot_lets_go(m: &Mob, held: Option<&str>) -> bool {
    match held {
        None => m.def().ride.is_none() && !m.tamed,
        Some(h) => h == "minecraft:shears",
    }
}

/// リードでつなぐ・外す。player_interact から 2 回呼ぶ: ほかの触り方（餌・乳しぼり・毛刈り・染める・鞍・ハーネス・ブラシ）より
/// 先（late = false）と、どれも効かなかったあと（late = true）。
/// BDS 1.26.70.3 で測った（12/22 #1545 bp/Karo1545aK・K2）。前は何を持って触ってもリードが先に外れ、餌もやれず、乗れなかった:
/// - 自分が持っている: 素手・リード・名札・ハサミ（羊も毛刈りより先）は外れる。餌・染料・牛乳・鞍・ハーネス・ブラシ・馴らした狼の肉は効いて、
///   リードは付いたまま。効かない物（棒・石・ニンジン・恋の途中の小麦）は外れる
/// - 柵に結んだ: リードを持って触ると自分が持つ（前のリードは落ちる）。ハサミで外れる。ほかの物・素手では外れない（素手は knot_lets_go）
pub fn leash_interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, late: bool, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let creative = s.game_mode == 1;
    let player_uid = s.runtime_id as i64;
    let held = s.inv.held().map(|h| shared.tables.name(h.id).to_string());
    let held = held.as_deref();
    let lead = held == Some("minecraft:lead");
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    if m.dead.is_some() {
        return false;
    }
    let mine = m.leash.is_some_and(|l| l.0 == id);
    let release = if mine {
        late || lead || matches!(held, None | Some("minecraft:name_tag" | "minecraft:shears"))
    } else {
        // 柵の結び目と同じく、柵の所で編集できる人だけ
        let Some(k) = m.knot.filter(|_| if late { knot_lets_go(m, held) } else { lead || held == Some("minecraft:shears") }) else {
            return !late && lead && take_leash(ents, sessions, shared, id, target, player_uid, out);
        };
        let at_knot = ents.mobs.list.get(&k).map(|o| [0, 1, 2].map(|i| o.pos[i].floor() as i32));
        if at_knot.is_some_and(|p| !crate::game::players::may_edit(s, shared, p)) {
            return false;
        }
        true
    };
    if !release {
        return false;
    }
    let m = ents.mobs.list.get_mut(&target).unwrap();
    unleash(m, out);
    send_to(out, &m.viewers, &mob_sound("lead.unleash", m.center(), ""));
    let at = lead_drop_at(m);
    if !creative {
        drop_lead(ents, shared, sessions, out, at);
    }
    // 結び目から自分の手へ
    if !mine && lead {
        take_leash(ents, sessions, shared, id, target, player_uid, out);
    }
    true
}

/// 自分の持つリードでつなぐ（音 lead.leash・持っているリードが 1 減る）
fn take_leash(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, player_uid: i64, out: &mut Outbox) -> bool {
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.leash.is_some() || !leashable(m) {
        return false;
    }
    m.leash = Some((id, player_uid as u64));
    m.persistent = true;
    m.meta_dirty = true;
    send_to(out, &m.viewers, &mob_sound("lead.leash", m.center(), ""));
    use_held(sessions, shared, id, None, out);
    true
}

/// リードを落とす。
pub fn drop_lead(ents: &mut Entities, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, at: [f32; 3]) {
    if let Some(st) = stack_of(shared, "minecraft:lead", 0) {
        ents.spawn_item(shared, sessions, out, st, at, [0.0, 0.2, 0.0], 10);
    }
}

/// すぐそばの 2 体が、歩いて触れ合えるか（近さだけでは、壁の向こうの相手とも子ができる）。
/// BDS 1.26.70.3 12/23（par/OpPc・OpPh。1 マスの囲い 2 つを 1 ブロックで仕切った牛と豚・各 2 回）: 石・ガラス・板ガラス・柵・閉じた
/// フェンスゲート・深さ 4 の穴（見えるが歩けない）をはさむと生まれず、頭の高さだけふさいだ仕切りは、くぐれる豚だけが生まれた。
/// 回り道があれば歩いて寄ってから生まれた。→ 見えるかではなく、歩いて行けるか
pub(super) fn can_meet(m: &mut Mobs, shared: &Shared, a: u64, b: u64) -> bool {
    let (Some(x), Some(y)) = (m.list.get(&a), m.list.get(&b)) else { return false };
    if x.dim != y.dim {
        return false;
    }
    let (dim, pa, pb, d) = (x.dim, x.pos, y.pos, x.def());
    let tall = (d.height.ceil() as i32).max(1);
    let foot = |p: [f32; 3]| [p[0].floor() as i32, (p[1] + 0.01).floor() as i32, p[2].floor() as i32];
    let (from, to) = (foot(pa), foot(pb));
    if from == to {
        return true;
    }
    let mid = |p: [f32; 3]| [p[0], p[1] + d.height * 0.5, p[2]];
    let _d = crate::game::dim::enter(dim);
    let t = m.terrain_in(dim);
    // 泳ぐ・飛ぶ・溶岩を歩くモブは道（床のある所だけ）で測れない: 間に何も無ければよい
    let wet = |t: &mut super::physics::Terrain, p: [i32; 3]| t.kind(shared, p).is_some();
    let floating = t.boxes(shared, [from[0], from[1] - 1, from[2]]).is_empty() && t.boxes(shared, from).is_empty();
    if floating || wet(t, from) || wet(t, to) {
        return open_between(t, shared, mid(pa), mid(pb));
    }
    let route = super::path::find(t, shared, from, to, tall, false, 200);
    let Some(&end) = route.last() else { return false };
    // 相手の足元が立てない見立ての所（ベッドの上など）は、道が隣で終わる
    let there = end == to || ((end[0] - to[0]).abs() <= 1 && (end[1] - to[1]).abs() <= 1 && (end[2] - to[2]).abs() <= 1 && open_between(t, shared, mid(pa), mid(pb)));
    // 大回りの道は、寄ってから（まだ壁の向こう）
    there && route.len() <= 4
}

/// a から b までの間に、当たる箱が 1 つも無いか（0.1 刻み。細い柵・板ガラスも見る。長くて 3 ブロック）
fn open_between(t: &mut super::physics::Terrain, sh: &Shared, a: [f32; 3], b: [f32; 3]) -> bool {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let n = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / 0.1).ceil() as i32;
    (0..=n).all(|i| {
        let k = i as f32 / n.max(1) as f32;
        let p = [a[0] + d[0] * k, a[1] + d[1] * k, a[2] + d[2] * k];
        let c = [p[0].floor(), p[1].floor(), p[2].floor()];
        let l = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
        // 柵は 1 段下の箱が上へはみ出す（高さ 1.5）
        [0, 1].into_iter().all(|dy| {
            let h = l[1] + dy as f32;
            let q = [c[0] as i32, c[1] as i32 - dy, c[2] as i32];
            let at = t.block(sh, q);
            !super::physics::shape_with(sh, &mut |r| t.block(sh, r), q, at).iter().any(|x| l[0] >= x[0] && l[0] <= x[3] && h >= x[1] && h <= x[4] && l[2] >= x[2] && l[2] <= x[5])
        })
    })
}

/// 子の出る所: 親の足元のブロックの真ん中・床から半ブロック上（BDS 1.26.70.3 12/23・par/OpPc: 牛と豚・角と 1 マス幅の通路と
/// 下付きハーフの上で 12 回とも）。親の間の点や、壁ぎわの親の位置そのままだと、壁の中・向こう側へ出る。
/// 半ブロックより高い床（ベッド・土の道・耕地）では、床にめり込まない高さ
pub(super) fn birth_spot(p: [f32; 3]) -> [f32; 3] {
    let y = (p[1] + 0.01).floor();
    [p[0].floor() + 0.5, (y + 0.5).max(p[1]), p[2].floor() + 0.5]
}

/// 2 体が子を作る。
#[allow(clippy::too_many_arguments)]
fn breed(m: &mut Mobs, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, a: u64, b: u64) {
    // 親の次元に子を産む（src/game/dim.rs）
    let _dim = crate::game::dim::enter(m.list[&a].dim);
    let (da, db, pos, yaw, cause) = {
        let x = &m.list[&a];
        let y = &m.list[&b];
        (x.def, y.def, x.pos, x.yaw, x.love_cause.or(y.love_cause))
    };
    let ta = &super::tables().defs[da];
    let tb = &super::tables().defs[db];
    // 馬とロバ → ラバ（BDS の決まり。表には書かれていない）
    let child_id = match (ta.id.as_str(), tb.id.as_str()) {
        ("minecraft:horse", "minecraft:donkey") | ("minecraft:donkey", "minecraft:horse") => "minecraft:mule",
        ("minecraft:trader_llama", _) | (_, "minecraft:trader_llama") => "minecraft:llama",
        _ => ta.id.as_str(),
    };
    // 行動パックのモブ: breedable の breeds_with の baby_type（相手の種類が合うもの）・offspring の offspring_pairs（あれば優先）
    let bp_child = ta.bpx.as_deref().and_then(|x| {
        x.offspring
            .as_ref()
            .and_then(|o| o.iter().find(|p| p.0 == tb.id))
            .map(|p| p.1.clone())
            .or_else(|| x.breedable.as_ref().and_then(|b| b.with.iter().find(|w| (w.0 == tb.id || w.0.is_empty()) && !w.1.is_empty())).map(|w| w.1.clone()))
    });
    let child_id = bp_child.as_deref().unwrap_or(child_id);
    let Some(child_def) = super::tables().find(child_id) else { return };
    for x in [a, b] {
        if let Some(p) = m.list.get_mut(&x) {
            p.love = 0;
            p.mate_t = 0;
            p.love_cause = None;
            p.breed_cd = BREED_COOLDOWN;
            p.ai.mate = None;
            p.ai.goal = None;
            p.meta_dirty = true;
        }
    }
    // カエルは身ごもる・スニッファーは卵（newmob.rs）
    if super::newmob::breed(m, shared, ents, sessions, out, a) {
        if cause.is_some() {
            let xp = rng.range(1, 7);
            ents.orbs.spawn(shared, sessions, out, pos, xp, rng);
        }
        return;
    }
    let orb_at = pos;
    let pos = birth_spot(pos);
    // karo の entitySpawn（before）: 取消すると子は生まれない（親の恋は終わる。script/kevents_dmg.rs）
    if crate::script::kevents_dmg::spawn_before(child_def, pos, crate::game::dim::current(), "Born") {
        return;
    }
    let rid = crate::script::events::born_scope(|| m.spawn(shared, child_def, pos, yaw, true));
    let dur = super::tables().defs[child_def].baby.as_ref().map(|x| x.duration).unwrap_or(1200);
    if let Some(c) = m.list.get_mut(&rid) {
        c.baby_ticks = (dur * 20).max(1);
        c.parent = Some(a);
        // 羊の子は親の色を混ぜた色（混ざらない組はどちらか）
        if super::tables().defs[child_def].shear.is_some() {
            let pc = child_colour(m.list[&a].color, m.list[&b].color, rng.next() % 2 == 0);
            if let Some(c) = m.list.get_mut(&rid) {
                c.color = pc;
            }
        }
    }
    // 行動パックの genetics: 子は親それぞれから 1 つずつ受け継ぐ（main は親 a・hidden は親 b から。mutation_rate で範囲の中から選び直す。
    // どちらの親の値を main にするかは推測）
    if let Some(gn) = super::tables().defs[child_def].bpx.as_deref().and_then(|x| x.genetics.clone()) {
        let pg = |r: u64| m.list.get(&r).and_then(|x| x.bpx.as_ref()).map(|s| s.genes.clone()).unwrap_or_default();
        let (ga, gb) = (pg(a), pg(b));
        if ga.len() == gn.genes.len() && gb.len() == gn.genes.len() {
            let genes: Vec<(i32, i32)> = gn
                .genes
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let mut pick = |p: (i32, i32)| {
                        let v = if rng.next() % 2 == 0 { p.0 } else { p.1 };
                        if rng.f32() < gn.mutation { rng.range(g.range.0, g.range.1) } else { v }
                    };
                    (pick(ga[i]), pick(gb[i]))
                })
                .collect();
            if let Some(cm) = m.list.get_mut(&rid) {
                cm.bpx.get_or_insert_with(Default::default).genes = genes;
            }
        }
    }
    // trust: 繁殖させた人を信じる（BDS のキツネ。love_cause の人）
    if super::tables().defs[child_def].bpx.as_deref().is_some_and(|x| x.flags & crate::game::bp::entity::flag::TRUST != 0) {
        if let Some(rt) = cause.and_then(|c| sessions.get(&c)).map(|s| s.runtime_id as i64) {
            if let Some(cm) = m.list.get_mut(&rid) {
                cm.bpx.get_or_insert_with(Default::default).trusted.push(rt);
            }
        }
    }
    // バニラのキツネも同じ（fox.json の entity_born は trusting_fox を足す。minecraft.wiki「Fox」: 人が繁殖させた子は、その人から逃げない。
    // 前は何もせず、育てた人からも逃げた）
    if let Some(s) = cause.and_then(|c| sessions.get(&c)) {
        let key = super::tame::owner_key(s);
        if let Some(x) = m.list.get_mut(&rid).filter(|x| x.def().special == super::newmob::Special::Fox) {
            x.ai.x.trust.push(key);
        }
    }
    // 飼っている親の子は飼われて生まれる（entity_born → spawn_tame_baby。tame.rs）
    super::tame::born(m, rid, a, b);
    super::goat::bred(m, rid, a, b, rng);
    // 生まれた音: 子の目の高さで born（子の種類）。BDS 1.26.70.3 で撮った（牛: 出た所 +0.5525 = 高さ 1.3 × 子の大きさ 0.5 × 0.85）。
    // 子は出たばかりで、まだだれにも見せていない（AddActor のあとに鳴らす = first_sounds）。前は親の ambient.baby で、生まれたのが分からなかった（12/14 実機）
    if let Some(c) = m.list.get_mut(&rid) {
        // BDS 1.26.70.3 12/23（par/OpVc・7 種）: 出た所（床 + 0.5。birth_spot）＋ 子の目の高さ。子供の印つき
        let at = c.eye();
        c.first_sounds.push(("born", at));
    }
    if super::dbg() {
        eprintln!("モブ: {} {a} と {b} から子 {child_id} {rid}（{} tick で大人）", ta.id, dur * 20);
    }
    // 経験値 1〜7（domobloot に関わらず。BDS と同じ）
    if cause.is_some() {
        let xp = rng.range(1, 7);
        ents.orbs.spawn(shared, sessions, out, orb_at, xp, rng);
    }
}

/// 手に持つ物を 1 つ使う（クリエイティブは減らさない）。into があれば、その物に替える（バケツ → 牛乳）。
pub fn use_held(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, into: Option<Stack>, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.game_mode == 1 && into.is_none() {
        return;
    }
    let slot = s.inv.held_slot as usize;
    let cur = s.inv.main[slot].clone();
    let Some(mut cur) = cur else { return };
    if s.game_mode != 1 {
        cur.count = cur.count.saturating_sub(1);
    }
    let left = (cur.count > 0).then_some(cur);
    match (left, into) {
        (None, Some(n)) => {
            s.inv.set(Inv::Main, slot, Some(n));
        }
        (left, Some(n)) => {
            s.inv.set(Inv::Main, slot, left);
            let (rest, touched) = s.inv.add(n, &shared.tables);
            for t in touched {
                s.resend_slot(t);
            }
            if let Some(r) = rest {
                s.events.push(crate::game::session::Event::Drop(vec![r]));
            }
        }
        (left, None) => {
            s.inv.set(Inv::Main, slot, left);
        }
    }
    s.resend_slot(slot);
    s.events.push(crate::game::session::Event::Equipment);
    let _ = out;
}

fn stack_of(shared: &Shared, name: &str, meta: u32) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta, count: 1, block_rid: shared.tables.item_block(name, meta), nbt: None, stack_id: 0 })
}

/// 名札の名前（アイテムの display.Name）
fn custom_name(h: &Stack) -> Option<String> {
    h.nbt.as_ref()?.compound("display")?.str("Name").map(String::from).filter(|n| !n.is_empty())
}

/// 毛を刈る（ハサミ・ディスペンサー共通）。刈れたら true（ハサミの耐久は呼ぶ側）。
pub fn shear(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64) -> bool {
    shear_at(ents, sessions, shared, out, rng, target, None)
}

/// 毛を刈る。`at` があれば音はその場所で（ディスペンサー: 出す所で ent なし。BDS 1.26.70.3）
#[allow(clippy::too_many_arguments)]
pub fn shear_at(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64, at: Option<[f32; 3]>) -> bool {
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    let d = m.def();
    let Some(table) = d.shear.as_ref() else { return false };
    // 銅のゴーレムは花を持っているときだけ切れる（more2.rs。BDS 1.26.70.3: 花が無ければ何も起きない）
    if m.dead.is_some() || m.sheared || m.is_baby() || d.id == "minecraft:copper_golem" {
        return false;
    }
    m.sheared = true;
    m.meta_dirty = true;
    let c = m.center();
    let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: m.color, difficulty: shared.body.difficulty(), luck: 0 };
    let drops = super::tables().roll(table, &ctx, &shared.tables, rng);
    match at {
        Some(p) => send_to(out, &m.viewers, &mob_sound("shear", p, "")),
        None => send_to(out, &m.viewers, &said(m, "shear", c)),
    }
    for st in drops {
        let v = [(rng.f32() - 0.5) * 0.2, 0.3, (rng.f32() - 0.5) * 0.2];
        ents.spawn_item(shared, sessions, out, st, c, v, 10);
    }
    true
}

/// ムーシュルームの毛刈り: きのこを 5 つ落として牛になる（BDS 1.26.70.3: 出来事 2009・音 shear・きのこは 1 つずつ 5 個）。
pub fn shear_mooshroom(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64) -> bool {
    shear_mooshroom_at(ents, sessions, shared, out, rng, target, None)
}

/// ムーシュルームの毛刈り。`at` があれば音はその場所で・粒は体の真ん中（ディスペンサー。BDS 1.26.70.3: 2009 は y + 0.65）
#[allow(clippy::too_many_arguments)]
pub fn shear_mooshroom_at(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, rng: &mut Rng, target: u64, at: Option<[f32; 3]>) -> bool {
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    if m.dead.is_some() || m.is_baby() || m.def().id != "minecraft:mooshroom" {
        return false;
    }
    let Some(cow) = super::tables().find("minecraft:cow") else { return false };
    let (pos, yaw, name, health, brown) = (m.pos, m.yaw, m.name.clone(), m.health, m.variant == 1);
    let c = m.center();
    match at {
        Some(p) => {
            send_to(out, &m.viewers, &pk::level_event(2009, c, 16));
            send_to(out, &m.viewers, &mob_sound("shear", p, ""));
        }
        None => {
            send_to(out, &m.viewers, &pk::level_event(2009, [pos[0], pos[1] + 1.1, pos[2]], 16));
            send_to(out, &m.viewers, &said(m, "shear", c));
        }
    }
    if let Some(st) = stack_of(shared, if brown { "minecraft:brown_mushroom" } else { "minecraft:red_mushroom" }, 0) {
        for _ in 0..5 {
            let v = [(rng.f32() - 0.5) * 0.2, 0.2 + rng.f32() * 0.05, (rng.f32() - 0.5) * 0.25];
            ents.spawn_item(shared, sessions, out, st.clone(), [pos[0], pos[1] + 1.125, pos[2]], v, 10);
        }
    }
    ents.mobs.remove(shared, target, out);
    let rid = ents.mobs.spawn_ex(shared, cow, pos, yaw, true, None);
    if let Some(n) = ents.mobs.list.get_mut(&rid) {
        n.name = name;
        n.health = health.min(n.health);
        n.persistent = true;
    }
    true
}

/// 鞍を付ける（触る・ディスペンサー共通）。付けたら true。
pub fn saddle(m: &mut Mob, out: &mut Outbox) -> bool {
    if !saddle_quiet(m) {
        return false;
    }
    send_to(out, &m.viewers, &said(m, "saddle", m.center()));
    true
}

/// 鞍を付ける（音は呼ぶ側で）
pub fn saddle_quiet(m: &mut Mob) -> bool {
    let d = m.def();
    if m.dead.is_some() || m.is_baby() || m.saddled {
        return false;
    }
    let Some(r) = d.ride.as_ref() else { return false };
    if !(r.saddle && (r.control != defs::Control::Ground || m.tamed || super::ride::born_tame(d))) {
        return false;
    }
    m.saddled = true;
    m.persistent = true;
    m.meta_dirty = true;
    true
}

/// 同じ種類のスポーンエッグを使ったら出る子の種類（BDS 1.26.70.3 12/23 に 76 種の卵で測った）。子が出ない種類は None。
/// 子の姿がある種類はその子、カエルはオタマジャクシ、硫黄キューブは小さいの。アレイは手の物として受け取る（newmob.rs）
fn egg_child_of(d: &defs::MobDef) -> Option<&str> {
    match d.id.as_str() {
        "minecraft:frog" => Some("minecraft:tadpole"),
        "minecraft:sulfur_cube" => Some(&d.id),
        "minecraft:tadpole" => None,
        id => d.baby.is_some().then_some(id),
    }
}

/// 同じ種類のスポーンエッグを使う: 相手と同じ所に子が 1 体（entity_born・原因 Born）。羊は親の色・飼っている狼と猫の子は飼われて出る・
/// 卵の名前は子に付く。サバイバルとアドベンチャーは卵が 1 個減る（BDS 1.26.70.3 12/23）
fn egg_child(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, name: Option<String>, out: &mut Outbox) -> bool {
    let Some(p) = ents.mobs.list.get(&target) else { return false };
    let Some(def) = egg_child_of(p.def()).and_then(|c| super::tables().find(c)) else { return false };
    let (pos, yaw, dim, color, wool) = (p.pos, p.yaw, p.dim, p.color, p.def().shear.is_some());
    // karo の entitySpawn（before）: 取消すると出さない（卵は減らない。ブロックに使ったときと同じ。ride.rs）
    if crate::script::kevents_dmg::spawn_before(def, pos, dim, "SpawnEgg") {
        return true;
    }
    let m = &mut ents.mobs;
    let rid = crate::script::events::born_scope(|| m.spawn_ex(shared, def, pos, yaw, true, Some("minecraft:entity_born")));
    if let Some(c) = m.list.get_mut(&rid) {
        if wool {
            c.color = color;
        }
        if name.is_some() {
            c.name = name;
        }
        c.meta_dirty = true;
    }
    super::tame::born(m, rid, target, target);
    // 飼った狼の子は飼い主が付くが、首輪の色は付かない（猫は親の色。BDS 1.26.70.3 12/23: 狼 9 体・猫 10 体）
    if let Some(c) = m.list.get_mut(&rid).filter(|c| c.def().id == "minecraft:wolf") {
        c.color = 0;
    }
    use_held(sessions, shared, id, None, out);
    true
}

/// 同じ種類のスポーンエッグを使ったか。飼い主が触った狼・猫の「おすわり」などより先に見る（BDS 1.26.70.3 12/23: 飼った狼・猫にも子が出る）
pub fn egg_interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(h) = sessions.get(&id).and_then(|s| s.inv.held().cloned()) else { return false };
    let Some(egg) = shared.tables.name(h.id).strip_prefix("minecraft:").and_then(|n| n.strip_suffix("_spawn_egg")) else { return false };
    let Some(m) = ents.mobs.list.get(&target).filter(|m| m.dead.is_none()) else { return false };
    let d = m.def();
    if d.custom.is_some() || super::egg_def(egg).is_none_or(|x| super::tables().defs[x].id != d.id) {
        return false;
    }
    egg_child(ents, sessions, shared, id, target, custom_name(&h), out)
}

/// 触ったときの動き（乗る・取引より前に見る）。何かしたら true。
pub fn interact(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let creative = s.game_mode == 1;
    let player_uid = s.runtime_id as i64;
    let Some(h) = s.inv.held().cloned() else {
        return false;
    };
    let item = shared.tables.name(h.id).to_string();
    // 水入りバケツで魚・ウーパールーパー・オタマジャクシをすくう（bucket.rs）
    if item == "minecraft:water_bucket" && super::bucket::catch(ents, sessions, shared, id, target, out) {
        return true;
    }
    // 空のバケツで大人の硫黄キューブをすくう（bucket.rs。小さいのはすくえない。BDS 1.26.70.3）
    if item == "minecraft:bucket" && super::bucket::catch_dry(ents, sessions, shared, id, target, out) {
        return true;
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() {
        return false;
    }
    let d = m.def();
    let c = m.center();
    let adult = !m.is_baby();
    // 名札
    if item == "minecraft:name_tag" {
        let Some(n) = custom_name(&h) else { return false };
        let prev = m.name.replace(n);
        m.persistent = true;
        m.meta_dirty = true;
        if let Some(s) = sessions.get(&id) {
            crate::script::events::name_tag(s, m, prev.as_deref());
        }
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // アイアンゴーレムを鉄インゴットで直す（iron_golem.json の interact: 傷があるときだけ・+25・音 irongolem.repair。
    // BDS 1.26.70.3 12/23: 99→100・40→65、しゃがんでいても同じ。満タンなら減らない・鉄ブロックと鉄塊では直らない）
    if item == "minecraft:iron_ingot" && d.id == "minecraft:iron_golem" {
        if m.health >= m.max_hp() {
            return false;
        }
        m.health = (m.health + 25.0).min(m.max_hp());
        m.meta_dirty = true;
        send_to(out, &m.viewers, &mob_sound("irongolem.repair", c, d.id.as_str()));
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // TNT 付きトロッコ: 火打石・ファイヤーチャージ・火属性の武器で導火線に火を付ける（tnt_minecart.json の interact の on_prime。
    // hurt_item・use_item が無いので、物は減らず傷まない。tntexplodes が false なら付かない。前は触っても何も起きなかった）
    if d.id == "minecraft:tnt_minecart" {
        let lighter = matches!(item.as_str(), "minecraft:flint_and_steel" | "minecraft:fire_charge");
        // 13 = 火属性（enchant.rs の表）
        if lighter || crate::game::survival::enchantments(&h).iter().any(|e| e.0 == 13) {
            if m.ai.fuse >= 0 || !super::tnt::ignites(shared) {
                return false;
            }
            super::cart::prime(m, super::cart::TNT_FUSE, out);
            if lighter {
                send_to(out, &m.viewers, &said(m, "ignite", c));
            }
            return true;
        }
    }
    // 火打石でクリーパーに火を付ける（BDS の creeper.json の interact: flint_and_steel・耐久 1）
    if item == "minecraft:flint_and_steel" && d.brain == defs::Brain::Exploder && d.id == "minecraft:creeper" {
        if m.ai.lit {
            return false;
        }
        m.ai.lit = true;
        m.ai.fuse = m.ai.fuse.max(0);
        m.meta_dirty = true;
        send_to(out, &m.viewers, &said(m, "fuse", c));
        if !creative {
            let s = sessions.get_mut(&id).unwrap();
            if let Some(i) = shared.tables.info(h.id) {
                let slot = s.inv.held_slot as usize;
                s.inv.set(Inv::Main, slot, crate::game::survival::damage_stack(h, 1, i.durability));
                s.resend_slot(slot);
            }
        }
        return true;
    }
    // ハサミ（羊の毛）
    if item == "minecraft:shears" {
        if !shear_mooshroom(ents, sessions, shared, out, rng, target) && !shear(ents, sessions, shared, out, rng, target) {
            return false;
        }
        // ハサミの耐久
        let s = sessions.get_mut(&id).unwrap();
        if !creative {
            if let Some(i) = shared.tables.info(h.id) {
                let slot = s.inv.held_slot as usize;
                s.inv.set(Inv::Main, slot, crate::game::survival::damage_stack(h, 1, i.durability));
                s.resend_slot(slot);
            }
        }
        return true;
    }
    // 乳しぼり（牛・ムーシュルーム・ヤギ）
    // （BDS 1.26.70.3: ヤギの音は milk_suspiciously。ムーシュルームの仲間の名前は mushroomcow）
    if item == "minecraft:bucket" && h.meta == 0 && adult && (d.families.iter().any(|f| f == "cow" || f == "mushroomcow") || d.id == "minecraft:goat") {
        send_to(out, &m.viewers, &said(m, if d.id == "minecraft:goat" { super::goat::milk_sound(m) } else { "milk" }, c));
        // 乳をしぼった牛は、もう距離では消えない（BDS 1.26.70.3 12/24: 自然に湧いた牛 6 頭のうち、しぼった 3 頭だけが 64 マス離れても残った。
        // 毛を刈った羊は残らなかった）。ヤギも同じとしたのは推測
        m.persistent = true;
        if let Some(milk) = stack_of(shared, "minecraft:milk_bucket", 0) {
            use_held(sessions, shared, id, Some(milk), out);
        }
        return true;
    }
    // きのこシチュー（ムーシュルーム）
    if item == "minecraft:bowl" && adult && d.id == "minecraft:mooshroom" {
        send_to(out, &m.viewers, &said(m, "milk_suspiciously", c));
        if let Some(stew) = stack_of(shared, "minecraft:mushroom_stew", 0) {
            use_held(sessions, shared, id, Some(stew), out);
        }
        return true;
    }
    // イルカに魚（BDS 1.26.70.3: 1 つ減って出来事 72）
    if d.id == "minecraft:dolphin" && adult && matches!(item.as_str(), "minecraft:cod" | "minecraft:salmon") {
        super::dolphin::fed(m);
        send_to(out, &m.viewers, &pk::actor_event(target, 72, 0));
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // 染める（羊）
    if d.shear.is_some() {
        if let Some(col) = dye_colour(&item, h.meta) {
            if m.color != col {
                m.color = col;
                m.meta_dirty = true;
                // BDS 1.26.70.3: 染めた音の出来事 1065（足元）
                send_to(out, &m.viewers, &pk::level_event(1065, m.pos, 0));
                use_held(sessions, shared, id, None, out);
                return true;
            }
            return false;
        }
    }
    // 鞍（ブタ・ストライダー・飼い慣らした馬）
    if item == "minecraft:saddle" && saddle(m, out) {
        use_held(sessions, shared, id, None, out);
        return true;
    }
    // 飼い慣らす（オオカミの骨など）
    if let Some((items, chance)) = d.tame.as_ref() {
        if !m.tamed && items.iter().any(|i| *i == item) {
            use_held(sessions, shared, id, None, out);
            let m = ents.mobs.list.get_mut(&target).unwrap();
            if rng.f32() < *chance && crate::script::events::tamed_before(m, sessions.get(&id)) {
                m.tamed = true;
                m.owner = Some(player_uid);
                // 首輪は赤（BDS: wolf の on_tame_collar_color・cat の cat_tame が minecraft:color 14）
                if d.id == "minecraft:wolf" || d.id == "minecraft:cat" {
                    m.color = 14;
                }
                m.persistent = true;
                m.meta_dirty = true;
                crate::script::events::tamed(m, sessions.get(&id));
                send_to(out, &m.viewers, &pk::actor_event(target, 7, 0)); // TamingSucceeded
            } else {
                send_to(out, &m.viewers, &pk::actor_event(target, 6, 0)); // TamingFailed
            }
            return true;
        }
    }
    // 子供に餌（育つのが早まる）
    if !adult {
        if let Some(b) = d.baby.as_ref() {
            if let Some((_, g)) = b.feed.iter().find(|(n, _)| *n == item) {
                let cut = ((m.baby_ticks as f32) * g).ceil() as i32;
                m.baby_ticks = (m.baby_ticks - cut).max(1);
                // BDS 1.26.70.3: 子供に食べさせると出来事 60（育つ粒）だけ（大人の 21・57 は出ない）
                send_to(out, &m.viewers, &pk::actor_event(target, 60, 0));
                use_held(sessions, shared, id, None, out);
                return true;
            }
        }
        return false;
    }
    // 大人に餌 → 恋をする
    if let Some(br) = d.breed.as_ref() {
        // しゃがんでいても食べさせられる（BDS 1.26.70.3 で しゃがんだまま牛に小麦を使うと恋をした。12/18 #1545）
        if br.items.iter().any(|i| *i == item) {
            if m.love > 0 || m.breed_cd > 0 || (br.tame && !m.tamed) {
                return false;
            }
            // パンダは 5 マス以内に竹が 8 本要る。無ければ食べるだけ（panda.json の environment_requirements。BDS 1.26.70.3 で竹なしだと
            // 食べ続けて子は生まれなかった）
            if d.id == "minecraft:panda" && !super::newmob::bamboo_near(shared, m.pos, m.dim) {
                send_to(out, &m.viewers, &pk::actor_event(target, 57, ((h.id as i32) << 16) | h.meta as i32));
                use_held(sessions, shared, id, None, out);
                return true;
            }
            m.love = LOVE_TICKS;
            m.love_cause = Some(id);
            m.persistent = true;
            m.meta_dirty = true;
            send_to(out, &m.viewers, &pk::actor_event(target, 21, 0));
            send_to(out, &m.viewers, &pk::actor_event(target, 57, ((h.id as i32) << 16) | h.meta as i32));
            // 食べさせた人の腕を振る（BDS 1.26.70.3 は餌やりのあと Animate 1 を本人にも送る。前は送らず、手が動かなかった。12/18 #1545）
            out.broadcast(sessions, &pk::animate(1, player_uid as u64, 0.0), None);
            if super::dbg() {
                eprintln!("モブ: {} {target} が恋をした", d.id);
            }
            // ウーパールーパーに熱帯魚入りバケツ: 水入りバケツが残る
            let into = if item.ends_with("_bucket") { stack_of(shared, "minecraft:water_bucket", 0) } else { None };
            use_held(sessions, shared, id, into, out);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod parent_tests {
    use super::follows_parent;

    #[test]
    fn who_follows_the_parent() {
        for (id, want) in [("cow", Some(1.1)), ("bee", Some(1.1)), ("goat", Some(1.0)), ("polar_bear", Some(1.25)), ("camel", Some(2.5)), ("wolf", None), ("cat", None), ("turtle", None), ("villager_v2", None), ("zombie", None)] {
            assert_eq!(follows_parent(&format!("minecraft:{id}")), want, "{id}");
        }
        assert_eq!(follows_parent("mc:cow"), None);
    }
}

#[cfg(test)]
mod sheep_tests {
    use super::{child_colour, dye_colour, sheep_colour};

    /// 2 つの染料で作る染料のレシピ（統合版の行動パック）と、混ざる組が同じか
    #[test]
    fn lambs_mix_like_dyes() {
        let c = |n: &str| dye_colour(&format!("{n}_dye"), 0).unwrap();
        for (a, b, to) in [
            ("white", "gray", "light_gray"),
            ("white", "black", "gray"),
            ("white", "red", "pink"),
            ("white", "green", "lime"),
            ("white", "blue", "light_blue"),
            ("red", "yellow", "orange"),
            ("red", "blue", "purple"),
            ("green", "blue", "cyan"),
            ("purple", "pink", "magenta"),
        ] {
            for first in [true, false] {
                assert_eq!(child_colour(c(a), c(b), first), c(to), "{a}・{b}");
                assert_eq!(child_colour(c(b), c(a), first), c(to), "{b}・{a}");
            }
        }
        // 混ざらない組・同じ色
        assert_eq!((child_colour(12, 15, true), child_colour(12, 15, false)), (12, 15));
        assert_eq!(child_colour(0, 0, false), 0);
    }

    #[test]
    fn colours_by_land() {
        let at = |t: &str, r: f32| sheep_colour(&[t.to_string()], r);
        assert_eq!(at("plains", 0.5), 0);
        assert_eq!(at("spawns_cold_variant_farm_animals", 0.5), 15);
        assert_eq!(at("spawns_warm_variant_farm_animals", 0.5), 12);
        let n = |want: i32| (0..100_000).filter(|i| sheep_colour(&[], (*i as f32 + 0.5) / 100_000.0) == want).count() as i32;
        for (c, w) in [(0, 81_836), (15, 5_000), (8, 5_000), (7, 5_000), (12, 3_000), (6, 164)] {
            assert!((n(c) - w).abs() < 30, "色 {c}: {}", n(c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 壁・ガラス・板ガラス・柵・穴をはさんだ 2 体は触れ合えない。間が空いていれば触れ合える（BDS 1.26.70.3 12/23・par/OpPc・OpPh・OpPv。#1545）
    #[test]
    fn can_meet_not_through_walls() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let stone = crate::game::blocks::state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        for id in ["minecraft:cow", "minecraft:pig", "minecraft:villager_v2"] {
            for (mid, ok) in [("air", true), ("stone", false), ("glass", false), ("glass_pane", false), ("oak_fence", false), ("fence_gate", false), ("穴", false)] {
                let mut m = Mobs::default();
                for x in -3..=5 {
                    for z in -3..=3 {
                        for y in 60..=68 {
                            let room = (0..=2).contains(&x) && z == 0 && y >= 64;
                            m.terrain.memo.insert([x, y, z], if room { sh.air } else { stone });
                        }
                    }
                }
                for y in 64..=65 {
                    let b = if mid == "穴" { sh.air } else { crate::game::blocks::state::of(&sh.blocks, &format!("minecraft:{mid}"), &[]).unwrap() };
                    m.terrain.memo.insert([1, y, 0], b);
                }
                if mid == "穴" {
                    for y in 60..64 {
                        m.terrain.memo.insert([1, y, 0], sh.air);
                    }
                }
                let def = super::super::tables().find(id).unwrap();
                let a = m.spawn(&sh, def, [0.5, 64.0, 0.5], 0.0, true);
                let b = m.spawn(&sh, def, [2.4, 64.0, 0.5], 0.0, true);
                assert_eq!(can_meet(&mut m, &sh, a, b), ok, "{id} の間に {mid}");
            }
        }
    }

    /// 子は親の足元のブロックの真ん中・床から半ブロック上。ベッド（0.5625）の上ではその高さ
    #[test]
    fn birth_spot_is_block_center() {
        assert_eq!(birth_spot([20.45, 100.0, 2.97]), [20.5, 100.5, 2.5]);
        assert_eq!(birth_spot([-0.3, 100.5, -10.7]), [-0.5, 100.5, -10.5]);
        assert_eq!(birth_spot([20.03, 100.5625, 14.35]), [20.5, 100.5625, 14.5]);
    }

    /// 柵に結んだモブも、素手・ハサミなら「外す」の文字が出る・自分でつないだモブも同じ・つないでいないモブはリードを持てば「つなぐ」
    #[test]
    fn knot_tied_mob_can_unleash() {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        let sh = Shared::new(None, cfg);
        let mut mobs = Mobs::default();
        let cow = mobs.spawn(&sh, super::super::tables().find("minecraft:cow").unwrap(), [0.5, 64.0, 0.5], 0.0, true);
        let me: ConnId = Default::default();
        let m = mobs.list.get_mut(&cow).unwrap();
        let lead = Some("minecraft:lead");
        assert_eq!(leash_text(m, me, lead), Some("action.interact.leash"));
        assert_eq!(leash_text(m, me, None), None);
        m.knot = Some(12345);
        assert_eq!(leash_text(m, me, None), Some("action.interact.unleash"));
        assert_eq!(leash_text(m, me, Some("minecraft:shears")), Some("action.interact.unleash"));
        // 餌ではリードは外れない・リードなら自分が持つ（BDS 1.26.70.3）
        assert_eq!(leash_text(m, me, Some("minecraft:wheat")), None);
        assert_eq!(leash_text(m, me, lead), Some("action.interact.leash"));
        m.knot = None;
        m.leash = Some((me, 7));
        assert_eq!(leash_text(m, me, None), Some("action.interact.unleash"));
    }

    /// リードで引くボート（BDS 1.26.70.3 で測った形: 5 までは引かない・張ったら人の方へ・7.2 より離れて壁で止まっていたら持ち上げる）
    #[test]
    fn boat_pull() {
        let z = [0.0; 3];
        // たるんでいる: 変えない
        assert_eq!(pull_vel(z, z, z, false, true, [4.0, 1.0, 0.0], 4.1), z);
        // 張った（動いている）: 人の方へ・持ち上げない
        let v = pull_vel([1.0, 0.0, 0.0], z, z, false, true, [6.0, 1.0, 0.0], 6.1);
        assert!(v[0] > 0.9 && v[0] <= 1.0 && v[2] == 0.0 && v[1] == 0.0, "{v:?}");
        // 段差で止まった（前の tick と同じ所）・7.2 より遠い: 持ち上げる
        let v = pull_vel(z, z, [0.0, -0.06, 0.0], false, true, [7.4, 1.6, 0.0], 7.6);
        assert!(v[1] > 0.0 && v[0] > 0.0, "{v:?}");
        // 人が直に乗っている: 引かない（wiki Lead）
        assert_eq!(pull_vel(z, z, z, true, false, [9.0, 0.0, 0.0], 9.0), z);
        // 人が下（崖の下）: 持ち上げない
        let v = pull_vel(z, z, z, false, true, [7.0, -3.0, 0.0], 7.7);
        assert_eq!(v[1], 0.0);
    }

    /// 人が真上へ上がる: 地面を離れて宙に付いてくる・真ん中どうし約 4.47 で宙に止まる（BDS 1.26.70.3 の bl-up.log）
    #[test]
    fn boat_lift_into_air() {
        // 人が 1.2 横・上にいる。ボートの真ん中から人の真ん中までの高さ dy
        let geo = |by: f32, hy: f32| {
            let d = [1.2, hy - by, 0.0];
            (d, (d[0] * d[0] + d[1] * d[1]).sqrt())
        };
        // 地面のボート・人の真ん中が 5 上: 浮き上がる
        let (d, dist) = geo(100.23, 105.4);
        let v = pull_vel([0.0, 100.375, 0.0], [0.0, 100.375, 0.0], [0.0; 3], false, true, d, dist);
        assert!(v[1] > 0.05, "{v:?}");
        // 宙で動かす: 人が 1 段上がるたびに +0.2 ほどで追い、落ちずに止まる
        let mut y = 100.23f32;
        let mut prev = y;
        let mut hy = 105.4f32;
        let mut first = vec![];
        for t in 0..400 {
            if t % 40 == 0 && t > 0 && hy < 112.0 {
                hy += 1.0;
            }
            let (d, dist) = geo(y, hy);
            let v = pull_vel([1.3, y, 0.0], [1.3, prev, 0.0], [0.0; 3], false, false, d, dist);
            prev = y;
            y += v[1];
            if (41..48).contains(&t) {
                first.push(v[1]);
            }
        }
        let (_, dist) = geo(y, hy);
        assert!((4.4..4.55).contains(&dist), "止まる長さ {dist}");
        // 1 段上がった直後に強く上がる（BDS は次の tick から +0.22）
        assert!(first.iter().cloned().fold(0.0, f32::max) > 0.15, "{first:?}");
        // 宙で止まっている: 1 tick に動くのは 0.01 未満
        let (d, dist) = geo(y, hy);
        let v = pull_vel([1.3, y, 0.0], [1.3, prev, 0.0], [0.0; 3], false, false, d, dist);
        assert!(v[1].abs() < 0.01, "{v:?}");
    }

    #[test]
    fn dyes() {
        assert_eq!(dye_colour("minecraft:red_dye", 0), Some(14));
        assert_eq!(dye_colour("minecraft:white_dye", 0), Some(0));
        assert_eq!(dye_colour("minecraft:light_blue_dye", 0), Some(3));
        assert_eq!(dye_colour("minecraft:ink_sac", 0), Some(15));
        assert_eq!(dye_colour("minecraft:dye", 1), Some(14));
        assert_eq!(dye_colour("minecraft:stone", 0), None);
    }
}
