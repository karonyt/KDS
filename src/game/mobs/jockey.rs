//! 子供のゾンビの仲間のジョッキー（統合版。BDS の minecraft:behavior.find_mount と、乗られる側の minecraft:rideable・behavior.mount_pathing）。
//!
//! 値はバニラの定義（data/vanilla/1.26.66/bp/entities/*.json）から。**本物の BDS では未確認**（測定器を使っていない）。
//!
//! - だれがジョッキーか: zombie・husk・drowned・frostbite・zombie_villager_v2 の entity_spawned は
//!   大人 9500・子供 425・子供のジョッキー 75（子供の 15%・全体の 0.75%）。出来事 as_baby_jockey・as_ranged_baby_jockey・spawn_baby_jockey でも。
//!   Java 版とちがい、ニワトリを一緒に湧かせるのではなく、近くにいるモブへ自分から乗りに行く。
//! - 探す（find_mount）: within_radius 16・start_delay 15 tick・max_failed_attempts 20（husk と zombie_villager_v2 は
//!   within_radius 16 だけ。書かれていない値の既定値は未確認なので、同じ 15・20 にしている）。
//!   target_needed は書かれていない（文書の既定値は false）ので、狙う相手がいなくても探す。priority 1 なので、人を狙うより先。
//!   探す間隔（1 秒ごと）・1 回の「失敗」の数え方（見つからない／5 秒たっても着けない）・乗れる近さ（殴れる近さ）は推定。
//! - 乗れる相手（rideable の family_types に baby_undead がある物と、席）: 下の seat_of。席は乗り物の大きさ（子供 0.5）を掛ける。
//!   スケルトンホースは family_types が zombie（子供のゾンビピグリンは zombie の仲間ではないので乗れない）。
//! - 乗ったあと: 乗り物に mount_pathing（track_target）があるので、乗っている者の狙う相手へ乗り物が向かう
//!   （速さの倍率はニワトリ・牛・羊・馬など 1.5、ブタ・ネコ・オオカミ・クモ・大人のゾンビなど 1.25）。乗っている者は届けば殴る（ai.rs の chase_and_hit）。
//!   乗り物が死ぬと降り（ride.rs の mob_riders）、また探す。
//! - 見た目: SetActorLink（ride.rs の mob_riders）と、乗っている者の flags 2（乗っている）・56（席の位置）。
//!
//! 未: ピグリンの子供のジョッキー（子供のホグリンに 3 段まで重なる）・チャンクを読み直したあとの乗ったまま（保存していない）・
//!     乗り物の側の「乗られている間は自分の振る舞いをやめる」細かい所（ニワトリはふだんの歩き回りに、狙う相手へ向かう動きを上書きするだけ）。

use super::*;

/// 探す半径（within_radius）
const RADIUS: f32 = 16.0;
/// 動き出すまで（start_delay。tick）
const START_DELAY: u64 = 15;
/// あきらめるまでの失敗の数（max_failed_attempts）
const MAX_FAILED: u8 = 20;
/// 探す間隔と、1 つの相手へ向かい続ける長さ（tick。推定）
const SEARCH_EVERY: u64 = 20;
const GIVE_UP_AFTER: u64 = 100;

/// 乗り物 v に、id の新しいモブを乗せて出す（addrider）。席とつながりは ride.rs の mob_riders が決める
pub(super) fn seat_new(m: &mut Mobs, shared: &Shared, v: u64, def: usize, event: &str) -> Option<u64> {
    let x = m.list.get(&v)?;
    let (pos, yaw, dim, keep, cave) = (x.pos, x.yaw, x.dim, x.persistent, x.cave);
    let _dim = crate::game::dim::enter(dim);
    let r = m.spawn_ex(shared, def, pos, yaw, keep, Some(event));
    let x = m.list.get_mut(&r)?;
    x.mount = Some(v);
    x.cave = cave;
    Some(r)
}

/// クモ・洞窟グモに乗って出る者（spider.json・cave_spider.json の entity_spawned: 100 体に 1 体。その 8 割は土地で決まる種類、
/// 合う土地が無ければスケルトン）。昼の空の下では乗らない（is_daytime・is_underground）
fn on_spider(ev: &str, day: bool, under: bool, tags: &[String], roll: &mut impl FnMut(i32) -> i32) -> Option<&'static str> {
    let special = match ev {
        "entity_spawned" => {
            if roll(100) != 0 {
                return None;
            }
            roll(100) < 80
        }
        "entity_spawned_with_biome_specific_jockey" => true,
        "entity_spawned_with_default_jockey" => false,
        _ => return None,
    };
    let has = |t: &str| tags.iter().any(|x| x == t);
    if special {
        if !day && !under {
            if has("frozen") {
                return Some("minecraft:stray");
            }
            if has("swamp") || has("mangrove_swamp") {
                return Some("minecraft:bogged");
            }
            if has("desert") {
                return Some("minecraft:parched");
            }
        }
        if has("nether") {
            return Some("minecraft:wither_skeleton");
        }
    }
    (!day || under).then_some("minecraft:skeleton")
}

/// 乗り手を連れて出るモブ（spawn_ex の終わり。バニラだけ。読み込みは呼ばれない）
pub(super) fn riders(m: &mut Mobs, shared: &Shared, rid: u64, event: &str) {
    let Some(x) = m.list.get(&rid) else { return };
    match x.def().id.as_str() {
        "minecraft:spider" | "minecraft:cave_spider" => {
            let p = [x.pos[0].floor() as i32, x.pos[1].floor() as i32, x.pos[2].floor() as i32];
            let dim = x.dim;
            let ev = event.trim_start_matches("minecraft:");
            if !ev.starts_with("entity_spawned") {
                return;
            }
            let mut rng = std::mem::replace(&mut m.rng, Rng::new());
            let top = m.terrain_in(dim).sky_top(shared, p[0], p[2]);
            let nether = [String::from("nether")];
            let tags = if dim == 1 { &nether[..] } else { spawn::biome_tags_at(shared, p).unwrap_or(&[]) };
            let who = on_spider(ev, dim == 0 && super::zhunt::is_day(shared), dim != 0 || p[1] <= top, tags, &mut |n| rng.below(n));
            m.rng = rng;
            if let Some(def) = who.and_then(|w| tables().find(w)) {
                seat_new(m, shared, rid, def, "minecraft:entity_spawned");
            }
        }
        super::strider::ID => super::strider::on_spawn(m, shared, rid, event),
        super::horse_trap::ID => super::horse_trap::on_spawn(m.list.get_mut(&rid).unwrap(), event),
        _ => {}
    }
}

/// クモに乗る骨の仲間の席（席の高さ − 0.5。スケルトン・ストレイ・ウィザースケルトンはクモで 0.54、ほかは 0.325 で 0.1 後ろ。
/// BDS 1.26.70.3 12/25 bp/KaroJk1 で測った位置: クモ 0.04、洞窟グモ −0.175・後ろ 0.1）
pub(super) fn spider_seat(vehicle: &str, rider: &str) -> Option<[f32; 3]> {
    let r = rider.strip_prefix("minecraft:")?;
    if !matches!(r, "skeleton" | "stray" | "wither_skeleton" | "bogged" | "parched") {
        return None;
    }
    match vehicle {
        "minecraft:spider" if !matches!(r, "bogged" | "parched") => Some([0.0, 0.04, 0.0]),
        "minecraft:spider" | "minecraft:cave_spider" => Some([0.0, -0.175, -0.1]),
        _ => None,
    }
}

/// 湧いた子供をジョッキーにするか（子供に決まったあとで呼ぶ。more.rs の zombie_baby_on_spawn）
pub fn on_spawn(id: &str, event: &str, rng: &mut Rng) -> bool {
    let ev = event.trim_start_matches("minecraft:");
    // ゾンビピグリンは定義に spawn_baby_jockey が無いので、ジョッキーにならない（more.rs の zombie_baby_on_spawn）。前はジョッキーにしていて、
    // トラップの中で大人に乗った子供が席の高さ（1.175 上）へ動き、天井の上＝囲いの外へ出ていた（12/23 #1610）
    id != "minecraft:zombie_pigman" && super::more::zombie_family(id) && (ev.ends_with("baby_jockey") || (ev == "entity_spawned" && rng.f32() < 75.0 / 500.0))
}

/// 子供のゾンビの仲間が乗れる相手なら、席（乗り物から見た 横・上・前後。rideable の seats.position）と
/// 乗り物が狙う相手へ向かう速さの倍率（mount_pathing の speed_multiplier）
pub fn seat_of(rider_id: &str, v: &Mob) -> Option<([f32; 3], f32)> {
    let d = v.def();
    let baby = v.is_baby();
    let wild = !v.tamed;
    let (seat, speed) = match d.id.strip_prefix("minecraft:")? {
        "chicken" if !baby => ([0.0, 0.48, 0.0], 1.5),
        "cat" | "ocelot" if wild => ([0.0, 0.35, 0.0], 1.25),
        "wolf" if wild => ([0.0, 0.625, -0.1], 1.25),
        "spider" => ([0.0, 0.54, -0.1], 1.25),
        "cave_spider" => ([0.0, 0.325, 0.0], 1.25),
        "cow" | "mooshroom" => ([0.0, if baby { 1.0 } else { 1.15 }, 0.0], 1.5),
        "pig" if !baby && !v.saddled => ([0.0, 0.7, 0.0], 1.25),
        "sheep" if baby => ([0.0, 0.7, -0.3], 1.5),
        "sheep" => ([0.0, if v.sheared { 0.9 } else { 0.975 }, 0.0], 1.5),
        "panda" if baby => ([0.0, 0.75, -0.2], 1.5),
        "panda" => ([0.0, 1.025, 0.0], 1.5),
        "horse" | "zombie_horse" if !baby && wild => ([0.0, 1.1, -0.2], 1.5),
        "donkey" if !baby && wild => ([0.0, 0.925, -0.2], 1.5),
        "mule" if !baby && wild => ([0.0, 0.975, -0.2], 1.5),
        // family_types が zombie（子供のゾンビピグリンの仲間は baby_undead・baby_zombie_pigman だけ）
        "skeleton_horse" if rider_id != "minecraft:zombie_pigman" => ([0.0, if baby { 1.2 } else { 1.1 }, -0.2], 1.5),
        // 大人のゾンビの仲間（ドラウンドには rideable が無い）
        "zombie" | "husk" | "zombie_pigman" | "zombie_villager_v2" | "frostbite" if !baby => ([0.0, 1.175, -0.35], 1.25),
        _ => return None,
    };
    let k = v.scale();
    Some(([seat[0] * k, seat[1] * k, seat[2] * k], speed))
}

fn hd2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}

/// 毎 tick（mod.rs の tick から。ride::mob_riders の前）。ジョッキーがいなければ何もしない。
pub fn tick(m: &mut Mobs, players: &[PlayerView]) {
    let jockeys: Vec<u64> = m.list.values().filter(|x| x.ai.jockey > 0 && x.dead.is_none()).map(|x| x.rid).collect();
    if jockeys.is_empty() {
        return;
    }
    let now = m.tick;
    // 席がふさがっている乗り物（1 席。seat_count 1）
    let mut taken: std::collections::HashSet<u64> = m.list.values().filter(|x| x.dead.is_none()).filter_map(|x| x.mount).collect();
    for j in jockeys {
        let Some(x) = m.list.get(&j) else { continue };
        let (pos, dim, id) = (x.pos, x.dim, x.def().id.clone());
        // 1. 乗っている: 乗り物が、乗っている者の狙う相手（人・zhunt.rs のモブ）へ向かう（mount_pathing）
        if let Some(v) = x.mount {
            let to = x.ai.target.and_then(|t| players.iter().find(|p| p.id == t && p.targetable && p.dim == dim)).map(|p| p.feet).or_else(|| x.ai.x.prey.and_then(|r| m.list.get(&r)).filter(|t| t.dead.is_none() && t.dim == dim).map(|t| t.pos));
            let Some(to) = to else { continue };
            let Some(vm) = m.list.get_mut(&v) else { continue };
            let Some((_, speed)) = seat_of(&id, vm) else { continue };
            // 自分で人を追っている乗り物（大人のゾンビ）・人が乗っている物はそのまま。すぐそばまで来たら止まる
            if vm.ai.target.is_some() || vm.rider.is_some() || vm.dead.is_some() || hd2(vm.pos, to) < 1.0 {
                continue;
            }
            // ai::go_to と同じ道の点（体の幅のマスの四角の角）
            let goal_b = super::path::node_of(to, super::path::wide_of(super::body_box(vm).0));
            if vm.ai.path_goal != Some(goal_b) && vm.age >= vm.ai.path_at + 10 {
                // 前の行き先（歩き回り・動く前の相手）への道を捨てる → ai::steer が探し直す
                vm.ai.path.clear();
                vm.ai.path_nocut.clear();
            }
            vm.ai.goal = Some((to, speed));
            continue;
        }
        // 2. 降りた（乗り物が死んだ・消えた）: 席を忘れる（見た目の flags 2・56 を戻す）
        if x.ai.jockey_seat.is_some() {
            let x = m.list.get_mut(&j).unwrap();
            x.ai.jockey_seat = None;
            x.meta_dirty = true;
        }
        let x = m.list.get(&j).unwrap();
        if x.age < START_DELAY {
            continue;
        }
        // 3. 向かっている相手がまだ乗れるか。5 秒たっても着けなければ失敗に数えてやめる
        let mut cur = x.ai.jockey_to;
        let mut failed = false;
        if let Some((v, _, since)) = cur {
            let ok = m.list.get(&v).is_some_and(|t| t.dead.is_none() && t.health > 0.0 && t.dim == dim && !taken.contains(&v) && t.rider.is_none() && seat_of(&id, t).is_some() && ai::dist2(t.pos, pos) <= (RADIUS + 4.0).powi(2));
            if !ok {
                cur = None;
            } else if now >= since + GIVE_UP_AFTER {
                cur = None;
                failed = true;
            }
        }
        // 4. 探す（いちばん近い、席の空いた乗れる相手）
        if cur.is_none() && !failed && (now + j) % SEARCH_EVERY == 0 {
            let best = m
                .list
                .values()
                .filter(|t| t.rid != j && t.dim == dim && t.dead.is_none() && t.health > 0.0 && t.mount.is_none() && t.rider.is_none() && !taken.contains(&t.rid))
                .filter(|t| ai::dist2(t.pos, pos) <= RADIUS * RADIUS && seat_of(&id, t).is_some())
                .min_by(|a, b| ai::dist2(a.pos, pos).total_cmp(&ai::dist2(b.pos, pos)));
            match best {
                Some(t) => cur = Some((t.rid, t.pos, now)),
                None => failed = true,
            }
        }
        // 5. 着いたら乗る（殴れる近さ。mount_distance は書かれていない = 既定の攻撃の届く距離）
        let mut mounted = None;
        if let Some((v, _, since)) = cur {
            let t = m.list.get(&v).unwrap();
            cur = Some((v, t.pos, since));
            let d = x.def();
            let reach = d.width / 2.0 + 1.0 + t.size().0 / 2.0;
            let vy = t.pos[1] - pos[1];
            if hd2(t.pos, pos) <= reach * reach && vy.abs() < 2.0 {
                mounted = seat_of(&id, t).map(|s| (v, s.0));
            }
        }
        let kind = mounted.and_then(|(v, _)| m.list.get(&v)).map_or("", |t| t.def().id.as_str());
        let x = m.list.get_mut(&j).unwrap();
        if let Some((v, seat)) = mounted {
            x.mount = Some(v);
            x.mount_kind = kind;
            x.ai.jockey_seat = Some(seat);
            x.ai.jockey_to = None;
            x.ai.goal = None;
            x.ai.path.clear();
            x.meta_dirty = true;
            taken.insert(v);
            if dbg() {
                eprintln!("ジョッキー {id} {j}: モブ {v} に乗った（席 {seat:?}）");
            }
            continue;
        }
        if x.ai.jockey_to.map(|c| c.0) != cur.map(|c| c.0) {
            x.ai.goal = None;
            x.ai.path.clear();
            if dbg() {
                eprintln!("ジョッキー {id} {j}: 乗る相手 {:?}（失敗 {}）", cur.map(|c| c.0), x.ai.jockey - 1 + failed as u8);
            }
        }
        x.ai.jockey_to = cur;
        if failed {
            x.ai.jockey += 1;
            if x.ai.jockey > MAX_FAILED {
                // max_failed_attempts: もう探さない（ふつうの子供に戻る）
                x.ai.jockey = 0;
                x.ai.jockey_to = None;
                if dbg() {
                    eprintln!("ジョッキー {id} {j}: 乗る相手を探すのをやめた");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jockey_events() {
        let mut rng = Rng::new();
        for ev in ["minecraft:as_baby_jockey", "minecraft:as_ranged_baby_jockey", "spawn_baby_jockey"] {
            assert!(on_spawn("minecraft:zombie", ev, &mut rng), "{ev}");
        }
        assert!(!on_spawn("minecraft:zombie", "minecraft:as_baby", &mut rng));
        assert!(!on_spawn("minecraft:skeleton", "minecraft:as_baby_jockey", &mut rng));
        // ゾンビピグリンはジョッキーにならない。子供は 4.25%（#1610）
        let pig = "minecraft:zombie_pigman";
        assert!((0..5000).all(|_| !on_spawn(pig, "minecraft:entity_spawned", &mut rng)) && !on_spawn(pig, "spawn_baby_jockey", &mut rng));
        let n = (0..20000).filter(|_| super::super::more::zombie_baby_on_spawn(pig, "minecraft:entity_spawned", &mut rng)).count();
        assert!((730..970).contains(&n), "{n}");
        // entity_spawned で子供になったうちの 15%（75 / (425 + 75)）
        let n = (0..20000).filter(|_| on_spawn("minecraft:husk", "minecraft:entity_spawned", &mut rng)).count();
        assert!((2600..3400).contains(&n), "{n}");
    }

    /// クモの騎手（JSON の割合と、土地・昼・地下の条件）
    #[test]
    fn spider_riders() {
        let t = |s: &str| vec![s.to_string()];
        let n = &mut |_: i32| 0;
        let (d, b) = ("entity_spawned_with_default_jockey", "entity_spawned_with_biome_specific_jockey");
        assert_eq!(on_spider(d, false, false, &t("swamp"), n), Some("minecraft:skeleton"));
        assert_eq!(on_spider(d, true, false, &[], n), None);
        assert_eq!(on_spider(d, true, true, &[], n), Some("minecraft:skeleton"));
        assert_eq!(on_spider(b, false, false, &t("swamp"), n), Some("minecraft:bogged"));
        assert_eq!(on_spider(b, false, false, &t("frozen"), n), Some("minecraft:stray"));
        assert_eq!(on_spider(b, false, false, &t("desert"), n), Some("minecraft:parched"));
        assert_eq!(on_spider(b, false, true, &t("desert"), n), Some("minecraft:skeleton"));
        assert_eq!(on_spider(b, true, true, &t("nether"), n), Some("minecraft:wither_skeleton"));
        assert_eq!(on_spider("become_hostile", false, false, &[], n), None);
        let mut rng = Rng::new();
        let k = (0..40000).filter(|_| on_spider("entity_spawned", false, false, &[], &mut |n| rng.below(n)).is_some()).count();
        assert!((280..530).contains(&k), "{k}");
    }

    /// バニラの定義: find_mount は 5 種の子供のジョッキーの component group に、rideable の baby_undead は seat_of の相手にある
    #[test]
    fn vanilla_defs() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/data/vanilla/1.26.66/bp/entities/");
        let read = |n: &str| std::fs::read_to_string(format!("{dir}{n}.json")).unwrap_or_else(|_| panic!("{n}.json"));
        for n in ["zombie", "husk", "drowned", "frostbite", "zombie_villager_v2"] {
            let s = read(n);
            assert!(s.contains("minecraft:behavior.find_mount"), "{n}");
            assert!(s.contains("\"within_radius\":16") || s.contains("\"within_radius\": 16"), "{n}");
        }
        for n in ["chicken", "cat", "ocelot", "wolf", "spider", "cave_spider", "cow", "mooshroom", "pig", "sheep", "panda", "horse", "zombie_horse", "donkey", "mule", "zombie", "husk", "zombie_pigman", "zombie_villager_v2", "frostbite"] {
            let s = read(n);
            assert!(s.contains("baby_undead"), "{n}");
            assert!(s.contains("minecraft:behavior.mount_pathing"), "{n}");
        }
        assert!(!read("drowned").contains("minecraft:rideable"));
        // 呼ぶ側だけあって、呼ばれる出来事が無い（#1610）
        let pig: serde_json::Value = serde_json::from_str(&read("zombie_pigman")).unwrap();
        assert!(pig["minecraft:entity"]["events"].get("spawn_baby_jockey").is_none());
    }
}
