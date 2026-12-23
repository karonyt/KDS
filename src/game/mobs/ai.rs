//! モブの考え（どこへ歩くか・誰を狙うか・いつ殴る/撃つ/爆発するか）と、歩く向きを速さに変える所。
//! 速さ: BDS の movement の値 s と、振る舞いの speed_multiplier m から、1 tick の歩み = 1.2×0.98×(s×m)²
//! （Java の歩くモブの式: 入力 s×m・加速 s×m・地面の摩擦 0.546 の釣り合い。ゾンビ 0.23 で約 1.2 ブロック/秒）。

use super::defs::{Brain, MobDef};
use super::{path, Action, Mob, PlayerView};
use crate::game::items::Rng;
use crate::game::session::Shared;
use crate::nethernet::server::ConnId;

pub struct Ctx<'a> {
    pub sh: &'a Shared,
    pub t: &'a mut super::physics::Terrain,
    pub players: &'a [PlayerView],
    pub tick: u64,
    pub rng: &'a mut Rng,
    pub sky: i32,
    pub difficulty: i32,
    pub path_budget: &'a mut usize,
    pub actions: &'a mut Vec<Action>,
}

pub(super) fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn hdist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)
}

/// 殴られた（狙う・怒る・逃げる・テレポート）。
pub fn is_llama(id: &str) -> bool {
    id == "minecraft:llama" || id == "minecraft:trader_llama"
}

pub fn on_hurt(m: &mut Mob, by: Option<ConnId>, rng: &mut Rng) {
    let d = m.def();
    // 眠っている村人は起きる（vlife.rs。立つ所へは次の tick に）
    super::vlife::wake(m);
    if d.special != super::newmob::Special::None && super::newmob::on_hurt(m, by) {
        return;
    }
    match d.brain {
        Brain::Vehicle | Brain::Stand | Brain::Hang => {}
        // ラマ・行商人のラマは逃げずに唾を吐き返す（BP: hurt_by_target → llama_angry の ranged_attack）
        Brain::Animal if by.is_some() && is_llama(&d.id) => {
            m.ai.target = by;
            m.ai.angry_until = m.age + 80; // BP の minecraft:angry duration 4
            // 唾は殴られてから約 2 秒後に 1 回（BDS 1.26.70.3 で 5 回殴って測った: どれも 2.0〜3.0 秒後に 1 回だけ。
            // wiki の Llama「fire rate 2 seconds」）。12/19 #1588: 前は殴られた tick にすぐ吐き（2 秒後にもう 1 回）、
            // 「殴ると同時に唾が飛んでくる」と言われた。続けて殴られても待ちは延ばさない（2 秒ごとに吐く）
            if m.ai.attack_cd == 0 {
                m.ai.attack_cd = 40;
            }
            m.ai.goal = None;
            m.ai.path.clear();
        }
        Brain::Animal | Brain::Idle => {
            // イルカは殴り返す（考えは mobfight.rs の think。BDS 1.26.70.3: 3・20 tick ごと）
            if by.is_some() && d.id == "minecraft:dolphin" {
                m.ai.target = by;
                m.ai.angry_until = m.age + 500;
            }
            if d.panic > 0.0 {
                m.ai.panic_until = m.age + 60 + (rng.next() % 40);
                m.ai.goal = None;
                m.ai.path.clear();
                m.ai.next_think = 0;
            }
        }
        Brain::Enderman => {
            m.ai.angry_until = m.age + 500;
            if by.is_some() {
                m.ai.target = by;
            }
            m.ai.tp_cd = 0; // 次の考えでテレポートしてよい
            m.meta_dirty = true;
        }
        Brain::Spider => {
            m.ai.angry_until = m.age + 200;
            if by.is_some() {
                m.ai.target = by;
            }
        }
        _ => {
            if by.is_some() {
                if m.ai.target != by {
                    // 殴られてすぐは殴り返さない: 飛ばされて着地してから間隔 1 つ分（BDS 1.26.70.3 12/23: ゾンビピグリンは殴られて 31 tick 後・
                    // ホグリンは 44〜46 後。前は同じ tick に殴り返した）
                    match d.id.as_str() {
                        "minecraft:zombie_pigman" => m.ai.attack_cd = m.ai.attack_cd.max(31),
                        "minecraft:hoglin" if m.ai.target.is_none() => m.ai.attack_cd = m.ai.attack_cd.max(44),
                        _ => {}
                    }
                }
                m.ai.target = by;
            }
            // ゾンビピグリン: 殴られて怒ると、まわりのゾンビピグリンも同じ人を狙う（minecraft:angry の broadcast_anger・
            // broadcast_anger_when_dying false = 倒れる一撃では知らせない）。トラップタワーで使われる動き。
            // 届く広さは表の broadcast_range 20 ではなく、BDS 1.26.70.3 で測ると当たりの箱を 12 広げた箱（critters.rs）
            if let (Some(p), true) = (by, d.id == "minecraft:zombie_pigman") {
                m.ai.angry_until = m.age + 500;
                if m.health > 0.0 && m.dead.is_none() {
                    super::critters::broadcast_anger(m.rid, p, 12.0, m.pos);
                }
            }
        }
    }
}

/// 相手のいない傷（火・マグマ・凍え・魔法など）で逃げる（Mob::hurt から）。
/// 原因ごとに BDS 1.26.70.3 で測った（12/23 bp/Karo1223MhP。牛・村人・オオカミ・シロクマに applyDamage 1 を 3 回ずつ）:
/// 下の表の原因では 3 回とも走り、触れた傷（ベリー・サボテン）・落ちた・溺れた・落ちてきた物・奈落などでは走らない。
/// damage_sources のあるモブ（オオカミ・シロクマの大人と、攻撃的なパンダ）は、書かれた原因だけ（魔法・ウィザーでは走らない）。
/// 前は人やモブに殴られた時だけ逃げ、マグマや火の上でも立ったまま死んだ
pub fn env_panic(m: &mut Mob, cause: &str) {
    let d = m.def();
    if d.panic <= 0.0 || d.bpx.is_some() || !matches!(d.brain, Brain::Animal | Brain::Idle) || d.special == super::newmob::Special::Armadillo {
        return;
    }
    let listed = matches!(cause, "campfire" | "soul_campfire" | "fire" | "fire_tick" | "freezing" | "lava" | "lightning" | "magma" | "temperature");
    let only_listed = match d.id.as_str() {
        "minecraft:wolf" | "minecraft:polar_bear" => !m.is_baby(),
        "minecraft:panda" => m.variant == 6,
        _ => false,
    };
    if !(listed || !only_listed && matches!(cause, "magic" | "wither" | "sonic_boom" | "entity_explosion")) {
        return;
    }
    if m.ai.panic_until <= m.age {
        m.ai.goal = None;
        m.ai.path.clear();
        m.ai.next_think = 0;
    }
    // 新しく走り始めるのは傷から 40 tick まで。始めた走りは終わりまで走る（12/23 bp/Karo1223MhT: 牛・村人・オオカミ・羊に 1 回だけ傷を与えて
    // 180 回とも、走りは 4 tick 後から、2 回目の走りの始まりは 22・31・40 tick 後まで）
    m.ai.panic_until = m.ai.panic_until.max(m.age + 40);
}

/// 見えるか（目から目へ 0.5 刻みで、箱のあるブロックが無いか。32 段まで）。
pub(super) fn sees(c: &mut Ctx, from: [f32; 3], to: [f32; 3]) -> bool {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = ((l / 0.5).ceil() as i32).min(64);
    for i in 1..n {
        let t = i as f32 / n as f32;
        let p = [(from[0] + d[0] * t).floor() as i32, (from[1] + d[1] * t).floor() as i32, (from[2] + d[2] * t).floor() as i32];
        let b = c.t.boxes(c.sh, p);
        if b.iter().any(|x| x[4] - x[1] > 0.5 && x[3] - x[0] > 0.5) {
            return false;
        }
    }
    true
}

pub(super) fn find_player<'p>(m: &Mob, c: &mut Ctx<'p>, range: f32, must_see: bool) -> Option<&'p PlayerView> {
    let eye = m.eye();
    let players = c.players;
    let mut best: Option<(&PlayerView, f32)> = None;
    // ドラウンドは相手が水の中か夜のときだけ狙う（drowned.json の nearest_attackable_target: in_water か is_daytime == false。
    // wiki Drowned: 昼は水の外の人を無視し、水に入ったときだけ襲う）。モブ相手は zhunt.rs
    let drowned_day = m.def().id == "minecraft:drowned" && super::zhunt::is_day(c.sh);
    for p in players.iter().filter(|p| p.targetable) {
        let d2 = dist2(eye, p.eye);
        if d2 > range * range || best.is_some_and(|b| b.1 <= d2) {
            continue;
        }
        if drowned_day && !c.t.is_water(c.sh, [p.feet[0].floor() as i32, (p.feet[1] + 0.1).floor() as i32, p.feet[2].floor() as i32]) {
            continue;
        }
        if must_see && !sees(c, eye, p.eye) {
            continue;
        }
        best = Some((p, d2));
    }
    best.map(|b| b.0)
}

/// 毎 tick の考え。
pub fn think(m: &mut Mob, c: &mut Ctx) {
    let d = m.def();
    if m.ai.attack_cd > 0 {
        m.ai.attack_cd -= 1;
    }
    if m.ai.stun > 0 {
        m.ai.stun -= 1;
    }
    // 乗り物・乗られているモブは自分で歩かない（ride.rs が動かす）
    if matches!(d.brain, Brain::Vehicle | Brain::Stand | Brain::Hang) || m.rider.is_some() {
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    // 金を眺めているピグリンは何もしない（barter.rs）
    if m.ai.x.admire != 0 {
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    // 卵を産む
    // 子供は産まない（BDS の chicken.json: spawn_entity は大人の成分だけ）・乗られている間も産まない（rider_count == 0）
    if let Some((item, lo, hi)) = d.lays.as_ref().filter(|_| !m.is_baby() && m.rider.is_none()) {
        m.ai.egg_in -= 1;
        if m.ai.egg_in <= 0 {
            // KARO_NEWMOB_FAST: 試験用に 1/60（5〜10 秒）
            m.ai.egg_in = c.rng.range(*lo, *hi) * if super::newmob::fast() { 1 } else { 20 } / if super::newmob::fast() { 3 } else { 1 };
            c.actions.push(Action::Lay { mob: m.rid, item: item.clone() });
        }
    }
    // ときどき声を出す（ambient。8 秒に 1 回くらい。送るのは Java の人にだけ: mod.rs の Action::Sound）
    if c.rng.next() % 160 == 0 {
        c.actions.push(Action::Sound { mob: m.rid, name: "ambient" });
    }
    // 逃げる（avoid_mob_type: クリーパー・ファントムがネコから、ネコ・ウサギなどが人から。tame.rs が決める）
    if let Some(from) = m.ai.x.flee_from {
        if m.ai.x.flee_until > m.age {
            if m.ai.fuse >= 0 {
                m.ai.fuse = -1;
            }
            m.ai.target = None;
            let sp = m.ai.x.flee_speed;
            flee(m, c, from, sp);
            face(m);
            return;
        }
        m.ai.x.flee_from = None;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    // 魚・イカ・イルカ: 水の中をうろうろ泳ぐ（前は泳ぐ処理が無く、水に入ると浮いたまま動かなかった。12/16 資源4）
    if is_swimmer(d) && m.ai.target.is_none() {
        swim_goal(m, c);
        face(m);
        return;
    }
    // ジョッキー（jockey.rs）: 乗る相手へ向かう（find_mount は priority 1。人を狙うより先）
    if let Some((_, to, _)) = m.ai.jockey_to.filter(|_| m.mount.is_none()) {
        m.ai.look_at = Some(to);
        go_to(m, c, to, 1.0);
        face(m);
        return;
    }
    // モブを狩るウーパールーパー（mobfight.rs）
    if super::mobfight::think(m, c) {
        face(m);
        return;
    }
    // 決まった振る舞いのモブ（newmob.rs）
    if d.special != super::newmob::Special::None && super::newmob::think(m, c) {
        face(m);
        return;
    }
    // 行動パックの独自モブ（custom_ai.rs）
    if d.bpx.is_some() && super::custom_ai::think(m, c) {
        face(m);
        return;
    }
    // 恋をしたホグリン: 相手へ寄るのが、人を殴るより先（hoglin.json の breed の priority 3 < melee_box_attack 4。BDS 1.26.70.3 は人が隣にいても
    // 子が生まれた。前は人を殴り続けて寄らず、生まれなかった）
    if m.love > 0 && m.ai.mate.is_some() && d.brain == Brain::Melee && d.breed.is_some() {
        if let Some((to, sp)) = m.ai.goal {
            go_to(m, c, to, sp);
        }
        face(m);
        return;
    }
    let target = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned();
    if m.ai.target.is_some() && target.is_none() {
        m.ai.target = None;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    // ファントム: 目印のまわりを回り、10〜20 秒ごとに急降下して 1 回殴る（phantom.rs）
    if d.flies && d.id == "minecraft:phantom" {
        super::phantom::think(m, c, target);
        return;
    }
    // ヴェックス: 漂って、2〜3 の間に来たら突く（vex.rs）
    if d.id == "minecraft:vex" {
        super::vex::think(m, c, target);
        face(m);
        return;
    }
    match d.brain {
        Brain::Melee | Brain::Spider | Brain::Enderman => {
            let hostile_now = match d.brain {
                // クモは暗い所（空の光が弱いか屋根の下）でだけ自分から狙う
                Brain::Spider => {
                    let e = m.eye();
                    c.sky < 8 || (e[1] as i32) <= c.t.sky_top(c.sh, e[0].floor() as i32, e[2].floor() as i32) || m.ai.angry_until > m.age
                }
                Brain::Enderman => m.ai.angry_until > m.age,
                _ => true,
            };
            if d.brain == Brain::Enderman {
                enderman_extra(m, c);
            }
            // クモは nearest_attackable_target の attack_interval 5（秒）: 2 tick ごとの考えで 1/100 の見込み → 10 tick に 1 回なら 1/20（平均 10 秒）。
            // 12/8 BDS で 5 マス先に 8 回出して、最初の一撃は 1.8〜9.9 秒・3 回は 14 秒たっても来なかった（推定の平均 12 秒）。殴られて怒ったときは待たない
            // 出てから 6 tick は狙わない（BDS 1.26.70.3: ゾンビ・ハスクは出て 0.3 秒で歩き出す。8 回とも同じ。12/13 測った）
            let first_scan = d.brain == Brain::Melee && m.age == 6;
            if m.ai.target.is_none() && hostile_now && !d.retaliate && (first_scan || (m.age > 6 && (c.tick + m.rid) % 10 == 0)) && !(d.brain == Brain::Spider && m.ai.angry_until <= m.age && c.rng.next() % 20 != 0) {
                if let Some(p) = find_player(m, c, reach(d), d.must_see) {
                    m.ai.target = Some(p.id);
                    // 狙ってすぐは殴らない（BDS 1.26.70.3: 出てすぐ届く所に人がいても、ゾンビ・ハスクは 0.3 秒で狙い 0.9〜1.05 秒で初めて殴る。
                    // ウィザースケルトンは 0.9〜1.15 秒。12/13 測った。12/13 までは狙った tick に殴っていた）
                    if d.brain == Brain::Melee {
                        m.ai.attack_cd = m.ai.attack_cd.max(super::more::first_hit(m));
                    }
                }
            }
            match (target, hostile_now) {
                // フロストバイトの 4 体に 1 体は氷の玉を投げる型（bp: as_ranged_* が 25%）。5 マスより遠いと投げ、3 マスより近いと殴る
                // （target_nearby_sensor の inside 3・outside 5。間は前のまま）。投げる間隔は 1〜2 秒・16 マスまで
                (Some(p), true) if d.id == "minecraft:frostbite" && frostbite_ranged(m) && {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    if dist > 5.0 {
                        m.ai.x.props2[0] = 1;
                    } else if dist < 3.0 {
                        m.ai.x.props2[0] = 0;
                    }
                    m.ai.x.props2[0] == 1
                } => {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    go_to(m, c, p.feet, 1.0);
                    if dist <= 16.0 && m.ai.attack_cd == 0 && sees(c, m.eye(), p.eye) {
                        // 投げる間隔は難しさで変わる（frostbite.json の ranged_mode_easy 3 秒・normal 1〜2 秒・hard 0.75〜1.5 秒。
                        // やさしい・むずかしいはバニラの定義から。BDS では未確認）
                        let (lo, hi) = match c.difficulty {
                            x if x <= 1 => (3.0, 3.0),
                            2 => (1.0, 2.0),
                            _ => (0.75, 1.5),
                        };
                        m.ai.attack_cd = ((lo + c.rng.f32() * (hi - lo)) * 20.0) as u32;
                        c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
                    }
                }
                // トライデントを持って湧いたドラウンド（6.25%）は、5 マスより遠いと投げ、3 マスより近いと殴る（target_nearby_sensor の
                // inside 3・outside 5。間は前のまま）。投げる間隔は 1〜3 秒・10 マスまで（drowned.json の ranged_mode: ranged_attack の
                // attack_interval 1〜3・attack_range 0〜10・shooter thrown_trident）。遠ければ近づく
                (Some(p), true) if drowned_thrower(m, c.sh) && {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    if dist > 5.0 {
                        m.ai.x.props2[0] = 0;
                    } else if dist < 3.0 {
                        m.ai.x.props2[0] = 1;
                    }
                    m.ai.x.props2[0] == 0
                } => {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    let clear = sees(c, m.eye(), p.eye);
                    if dist > 10.0 || !clear {
                        go_to(m, c, p.feet, 1.0);
                    } else {
                        m.ai.goal = None;
                        m.ai.path.clear();
                        if m.ai.attack_cd == 0 {
                            m.ai.attack_cd = ((1.0 + c.rng.f32() * 2.0) * 20.0) as u32;
                            c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
                        }
                    }
                }
                (Some(p), true) => chase_and_hit(m, c, &p),
                (Some(_), false) if d.brain == Brain::Spider => {
                    m.ai.target = None;
                }
                // ゾンビの仲間が村人などを追っている（zhunt.rs が goal を置く）: 歩き回らずにそこへ
                (None, _) if m.ai.x.prey.is_some() && m.ai.goal.is_some() => {
                    let (to, sp) = m.ai.goal.unwrap();
                    go_to(m, c, to, sp);
                }
                _ => idle_walk(m, c, 0.8),
            }
            // スライム・マグマキューブは跳んで進む（slime.rs）
            if super::slime::is_slime(m) {
                super::slime::hop(m, c.rng);
            }
        }
        Brain::Ranged => {
            if m.ai.target.is_none() && (c.tick + m.rid) % 10 == 0 {
                if let Some(p) = find_player(m, c, reach(d), d.must_see) {
                    m.ai.target = Some(p.id);
                    // 見つけてすぐには撃たない: BDS は狙ってから attack_interval（スケルトン 3 秒）たって 1 本目（12/8 BDS で撮った: 見つけて 3.0 秒）
                    if crossbow_mob(d) {
                        // BDS 1.26.70.3: ピリジャーは出て 5 tick で込め始め、1 本目は 2.6 秒（12/17 撮った）
                        m.ai.attack_cd = m.ai.attack_cd.max(5);
                    } else if m.ai.attack_cd == 0 {
                        let (_, lo, hi, _) = d.ranged.clone().unwrap_or_default();
                        let iv = lo + c.rng.f32() * (hi - lo).max(0.0);
                        let iv = if c.difficulty >= 3 { iv.min(2.0) } else { iv };
                        m.ai.attack_cd = (iv * 20.0) as u32;
                    }
                }
            }
            match target {
                // 子どものピグリンは武器を持たず、襲わない（minecraft.wiki: Baby piglins never spawn with weapons）
                Some(_) if d.id == "minecraft:piglin" && m.is_baby() => idle_walk(m, c, 1.0),
                Some(p) if d.id == "minecraft:piglin" && !holds_crossbow(m, c.sh) => {
                    // 金の剣のピグリン（BE の piglin は攻撃 5＋金の剣 4 = 普通 9。minecraft.wiki: 簡単 5.5・普通 9・難しい 13.5）
                    chase_and_hit_dmg(m, c, &p, 5.0);
                }
                Some(p) => {
                    let (_, lo, hi, range) = d.ranged.clone().unwrap_or_default();
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    let see = (c.tick + m.rid) % 4 != 0 || sees(c, m.eye(), p.eye);
                    if (dist > range * 0.75 || !see) && d.speed > 0.0 {
                        go_to(m, c, p.feet, 1.0);
                    } else {
                        m.ai.goal = None;
                        m.ai.path.clear();
                    }
                    // ブレイズ: 撃つ前 4 秒は溜める（flags 27 番・data 22 = 1・音 warn）→ 3 発を 6 tick おき → 3〜5 秒休む。
                    // BDS 1.26.70.3 で撮った（12/14）: 溜め 46.80 秒→撃つ 50.75・50.85/51.15/51.45 の 3 発・次の溜めは 4 秒後。
                    // 撃つ瞬間に印を下ろす。前は印を立てず 1 発ずつで、構えが見えなかった（12/14 運営）
                    if d.id == "minecraft:blaze" {
                        let want = if m.ai.x.st == 0 && m.ai.attack_cd > 0 && m.ai.attack_cd <= 80 && dist <= range { 1i64 << 27 } else { 0 };
                        if m.ai.x.lo & (1 << 27) != want {
                            if want != 0 {
                                c.actions.push(Action::Sound { mob: m.rid, name: "warn" });
                            }
                            m.ai.x.lo = (m.ai.x.lo & !(1 << 27)) | want;
                            m.meta_dirty = true;
                        }
                        if m.ai.x.st > 0 {
                            if m.age >= m.ai.x.cd && see {
                                m.ai.x.st -= 1;
                                m.ai.x.cd = m.age + 6;
                                c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
                            }
                        }
                    }
                    // ガスト: 狙って 1 秒で溜め（口を開ける flags 27 番・声 warn）→ 2 秒で撃つ → 1 秒休む（BDS の ghast.json の ranged_attack
                    // charge_charged_trigger 1・charge_shoot_trigger 2。Java の Ghast も 10 tick で声と顔・20 tick で撃ち −40 から数え直す）。
                    // 見えない間は溜めが減る。前は溜めずに 1 秒おきに撃ち、声も顔の変化もなかった（12/18 運営）
                    if d.id == "minecraft:ghast" {
                        if dist <= range && see && m.ai.attack_cd == 0 {
                            m.ai.x.cd += 1;
                            if m.ai.x.cd == 20 {
                                c.actions.push(Action::Sound { mob: m.rid, name: "warn" });
                                m.ai.x.lo |= 1 << 27;
                                m.meta_dirty = true;
                            }
                            if m.ai.x.cd >= 40 {
                                m.ai.x.cd = 0;
                                m.ai.attack_cd = 20;
                                m.ai.x.lo &= !(1 << 27);
                                m.meta_dirty = true;
                                c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
                            }
                        } else if m.ai.x.cd > 0 {
                            m.ai.x.cd -= 1;
                            if m.ai.x.cd < 20 && m.ai.x.lo & (1 << 27) != 0 {
                                m.ai.x.lo &= !(1 << 27);
                                m.meta_dirty = true;
                            }
                        }
                    } else if crossbow_mob(d) {
                        crossbow_tick(m, c, &p, dist <= range && see);
                    } else if dist <= range && see && m.ai.attack_cd == 0 {
                        let iv = lo + c.rng.f32() * (hi - lo).max(0.0);
                        let iv = if c.difficulty >= 3 { iv.min(2.0) } else { iv };
                        m.ai.attack_cd = (iv * 20.0) as u32;
                        if d.id == "minecraft:blaze" {
                            m.ai.x.st = 2;
                            m.ai.x.cd = m.age + 6;
                            // 3 発のあと休む 3〜5 秒＋溜め 4 秒
                            m.ai.attack_cd += 80 + 12;
                        }
                        c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
                    }
                }
                None => {
                    // 相手がいなくなった: 込めている途中ならやめる（込め終わった矢は持ったまま）
                    if m.ai.xb > 0 {
                        m.ai.xb = 0;
                        m.ai.x.lo &= !(XB_USING | XB_AIM);
                        m.meta_dirty = true;
                    }
                    if m.ai.x.lo & (1 << 27) != 0 && d.id == "minecraft:ghast" {
                        m.ai.x.lo &= !(1 << 27);
                        m.ai.x.cd = 0;
                        m.meta_dirty = true;
                    }
                    if m.ai.x.lo & (1 << 27) != 0 && d.id == "minecraft:blaze" {
                        m.ai.x.lo &= !(1 << 27);
                        m.ai.x.st = 0;
                        m.meta_dirty = true;
                    }
                    // 昼の日なたでは日陰へ（flee_sun の簡単なもの: 歩き回る）
                    idle_walk(m, c, 0.8);
                }
            }
        }
        Brain::Exploder if m.ai.lit => {
            // 火打石で付けた火は、人が離れても消えない
            m.ai.goal = None;
            m.ai.fuse = m.ai.fuse.max(0) + 1;
            if m.ai.fuse >= (d.explode.map(|e| e.1).unwrap_or(1.5) * 20.0) as i32 {
                c.actions.push(Action::Explode { mob: m.rid });
            }
        }
        Brain::Exploder => {
            if m.ai.target.is_none() && (c.tick + m.rid) % 10 == 0 {
                if let Some(p) = find_player(m, c, if d.custom.is_some() { reach(d) } else { d.follow.min(16.0) }, d.must_see) {
                    m.ai.target = Some(p.id);
                }
            }
            let (start, stop) = d.swell;
            match target {
                Some(p) => {
                    let dist = dist2(m.center(), [p.feet[0], p.feet[1] + 0.9, p.feet[2]]).sqrt();
                    if m.ai.fuse < 0 && dist <= start && sees(c, m.eye(), p.eye) {
                        m.ai.fuse = 0;
                        c.actions.push(Action::Sound { mob: m.rid, name: "fuse" });
                    }
                    if m.ai.fuse >= 0 {
                        m.ai.goal = None;
                        m.ai.look_at = Some(p.eye);
                        if dist > stop {
                            m.ai.fuse = -1;
                        } else {
                            m.ai.fuse += 1;
                            let fuse = (d.explode.map(|e| e.1).unwrap_or(1.5) * 20.0) as i32;
                            if m.ai.fuse >= fuse {
                                c.actions.push(Action::Explode { mob: m.rid });
                            }
                        }
                    } else {
                        go_to(m, c, p.feet, d.melee_speed);
                    }
                }
                None => {
                    m.ai.fuse = -1;
                    idle_walk(m, c, 0.8);
                }
            }
        }
        Brain::Animal if is_llama(&d.id) && m.ai.angry_until > m.age && target.is_some() => {
            // 怒ったラマ: 近づいて 2 秒ごとに唾（BP の llama_angry は ranged_attack・attack_range 64。間隔は Java の 40 tick）
            let p = target.unwrap();
            let dist = dist2(m.eye(), p.eye).sqrt();
            m.ai.look_at = Some(p.eye);
            if dist > 12.0 {
                go_to(m, c, p.feet, 1.0);
            } else {
                m.ai.goal = None;
                m.ai.path.clear();
            }
            if dist <= 64.0 && m.ai.attack_cd == 0 && sees(c, m.eye(), p.eye) {
                m.ai.attack_cd = 40;
                c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
            }
        }
        Brain::Animal => {
            if m.ai.panic_until > m.age {
                // 逃げる（Java の PanicGoal: 着いたら次の所を横 5・縦 4 から）
                if m.ai.goal.is_none() {
                    if let Some(pt) = random_spot(m, c, 5, 4) {
                        stroll_to(m, c, pt, d.panic);
                    }
                }
            } else if m.ai.mate.is_some() {
                // 恋の相手へ（life.rs が goal を決める）。誘いより先（BDS の cow は breed 3・tempt 4、Java も BreedGoal が TemptGoal より先）。
                // 逆だと麦を持ったままの人に 2 頭とも付いて行き、2 ブロックまで寄らずに子が生まれない
            } else if tempt(m, c) {
                // 食べ物を持った人に付いて行く
            } else if m.ai.follow.is_some() || m.leash.is_some() || m.knot.is_some() || m.knot_wait.is_some() {
                // 親・リードへ（life.rs が goal を決める）
            } else if d.id == "minecraft:iron_golem" && m.ai.goal.is_some() && (m.ai.x.prey.is_some() || m.ai.x.owner.is_some()) {
                // アイアンゴーレムが敵・怒っている人へ向かう（golem.rs が goal を置く）: 道を探して歩く。
                // 前は道なしでまっすぐ向かい、壁や段にぶつかってその場で跳ね続け、近くのスライムにも着けなかった（12/16 運営）
                let (to, sp) = m.ai.goal.unwrap();
                go_to(m, c, to, sp);
            } else {
                look_near(m, c);
                idle_walk(m, c, 0.6);
            }
            // 羊: 毛を刈られていたら草を食べる
            if m.sheared && d.shear.is_some() && c.rng.next() % 1000 == 0 {
                let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32 - 1, m.pos[2].floor() as i32];
                let h = c.t.block(c.sh, b);
                if c.sh.blocks.by_hash(h).is_some_and(|x| x.name == "minecraft:grass_block") {
                    c.actions.push(Action::EatGrass { mob: m.rid, at: b });
                }
            }
        }
        Brain::Still => {
            // 独自モブで歩く振る舞いが無いもの: 見るだけ
            if d.look {
                look_near(m, c);
            }
        }
        Brain::Vehicle | Brain::Stand | Brain::Hang => {}
        Brain::Idle => {
            // 村人: 眠る・逃げる・決まった所の近くにいる（vlife.rs が決める）
            if m.vl.is_some() && villager_think(m, c) {
                face(m);
                return;
            }
            look_near(m, c);
            // 村人は立っているだけ（たまに少し歩く）
            if c.rng.next() % 4 == 0 {
                wander(m, c, d.stroll.max(0.3));
            }
        }
    }
    face(m);
}

/// 村人の考え（vlife.rs の予定に従う）。決めたら true（ふつうの歩き回りをしない）。
fn villager_think(m: &mut Mob, c: &mut Ctx) -> bool {
    let d = m.def();
    let Some(v) = m.vl.as_ref() else { return false };
    if v.sleeping {
        // 眠っている: 動かない
        m.ai.goal = None;
        m.ai.path.clear();
        m.ai.look_at = None;
        return true;
    }
    if m.ai.panic_until > m.age {
        // 逃げる（Animal と同じ）
        if m.ai.goal.is_none() {
            if let Some(pt) = random_spot(m, c, 5, 4) {
                // 速さは villager_v2.json の behavior.panic 0.6 のまま（BDS 1.26.70.3 12/23: 1 tick に 0.19。前は 1.2 倍して 0.27）
                go_to(m, c, pt, d.panic.max(0.6));
            }
        }
        return true;
    }
    // 取引に使う物（エメラルドや買い取る品）を持った人が 6 ブロック以内にいると、立ち止まって見つめる。
    // BDS 1.26.70.3 の villager_v2.json: 職業ごとの behavior.trade_interest（priority 5・within_radius 6・interest_time 45・cooldown 2）。
    // 仕事（work 7）・家へ（move_indoors 6）より先。前はバニラの村人には無く、エメラルドを持っても反応しなかった（#1545）
    // 取引をまだ作っていない（だれも取引の画面を開いていない）村人は、職業の取引の表の 1 段目の wants で見る
    // （KDS は取引を画面を開いたときに作る。BDS 1.26.70.3 の実測: 出したばかりの司書でも、エメラルドを持って近づくと立ち止まって見つめた）
    let table = if m.trade.is_none() && super::villager::employed(m.variant) {
        m.def().professions.iter().find(|p| p.variant == m.variant).and_then(|p| super::tables().trades.get(&p.table))
    } else {
        None
    };
    if !m.is_baby() && m.mount.is_none() && m.def().id != "minecraft:zombie_villager_v2" && (m.trade.is_some() || table.is_some()) {
        {
            let t = m.trade.as_deref();
            let e = m.eye();
            let wanted = |held: &str| -> bool {
                match t {
                    Some(t) => {
                        let Some(id) = c.sh.tables.by_name(held).map(|i| i.id) else { return false };
                        t.visible().any(|(_, o)| o.a.id == id || o.b.as_ref().is_some_and(|b| b.id == id))
                    }
                    None => table.is_some_and(|tb| tb.first_tier_wants(held)),
                }
            };
            let who = if m.age >= v.interest_cd {
                c.players.iter().filter(|p| !p.held.is_empty() && dist2(e, p.eye) < 6.0 * 6.0 && wanted(&p.held)).min_by(|a, b| dist2(e, a.eye).total_cmp(&dist2(e, b.eye))).map(|p| p.eye)
            } else {
                None
            };
            let age = m.age;
            let v = m.vl.as_mut().unwrap();
            match who {
                Some(eye) => {
                    if v.interest_since == 0 {
                        v.interest_since = age.max(1);
                    }
                    if age < v.interest_since + 45 * 20 {
                        m.ai.goal = None;
                        m.ai.path.clear();
                        m.ai.look_at = Some(eye);
                        m.ai.look_until = 0;
                        m.ai.look_player = None;
                        return true;
                    }
                    // 45 秒見つめた: 2 秒休む
                    v.interest_since = 0;
                    v.interest_cd = age + 2 * 20;
                }
                None => {
                    if v.interest_since != 0 {
                        v.interest_since = 0;
                        v.interest_cd = age + 2 * 20;
                        m.ai.look_at = None;
                    }
                }
            }
        }
    }
    let Some(v) = m.vl.as_ref() else { return false };
    if m.ai.mate.is_some() {
        return true; // 繁殖の相手へ（vlife.rs が goal を決める）。行き先（anchor）が無い時間も、ほかへ歩き出さない
    }
    if v.anchor.is_none() && v.stroll {
        // 仕事の合間（vlife.rs の Phase::Work）: random_stroll（BDS villager_v2.json: priority 11・speed_multiplier 0.6・
        // interval は既定の 120 = 1 tick に 1/120）で歩き、止まっている間は近くの人を見る（look_at_player）
        if m.ai.mate.is_some() {
            return true;
        }
        if m.ai.goal.is_none() {
            look_near(m, c);
        }
        wander(m, c, 0.6);
        return true;
    }
    let Some((to, r, speed)) = v.anchor else { return false };
    if m.ai.mate.is_some() {
        return true; // 繁殖の相手へ（vlife.rs が goal を決める）
    }
    if hdist2(m.pos, to) > r * r || (to[1] - m.pos[1]).abs() > 3.0 {
        if m.ai.goal.is_none() || m.ai.next_think <= m.age {
            go_to(m, c, to, speed);
            m.ai.next_think = m.age + 20;
        }
    } else {
        if m.ai.goal.is_some_and(|g| hdist2(g.0, to) > r * r) {
            m.ai.goal = None;
            m.ai.path.clear();
        }
        look_near(m, c);
        // 近くで少しだけ動く
        if m.ai.goal.is_none() && m.ai.next_think <= m.age && r >= 3.0 {
            m.ai.next_think = m.age + 60 + c.rng.next() % 100;
            if c.rng.next() % 3 == 0 {
                let p = [to[0] + c.rng.range(-2, 2) as f32, to[1], to[2] + c.rng.range(-2, 2) as f32];
                let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
                if path::walkable(c.t, c.sh, b, 2, true) {
                    go_to(m, c, p, speed);
                }
            }
        }
    }
    true
}

/// 角度の差（-180〜180）
pub(super) fn wrap(a: f32) -> f32 {
    let d = a.rem_euclid(360.0);
    if d >= 180.0 { d - 360.0 } else { d }
}

/// cur を target から max 度以内に収める（Java の Mth.rotateIfNecessary）
fn keep_within(cur: f32, target: f32, max: f32) -> f32 {
    target - wrap(target - cur).clamp(-max, max)
}

/// 見る向き（Java の LookControl + BodyRotationControl）:
/// 頭は見る所へ 1 tick に 10 度（上下は 40 度）まで回り、見る所が無ければ体の向きへ戻る（上下は 5 度ずつ 0 へ）。
/// 歩いている間は体 = 進む向き（steer）で、頭は体から ±75 度まで。止まっている間は、頭が 10 tick 落ち着いたら体が 10 tick かけて頭の向きへそろう。
pub(super) fn face(m: &mut Mob) {
    if let Some(l) = m.ai.look_at {
        let e = m.eye();
        let (dx, dy, dz) = (l[0] - e[0], l[1] - e[1], l[2] - e[2]);
        let h = (dx * dx + dz * dz).sqrt();
        if h > 1e-5 || dy.abs() > 1e-5 {
            let ty = (-dx.atan2(dz)).to_degrees();
            let tp = (-dy.atan2(h)).to_degrees();
            m.head_yaw = rotlerp(m.head_yaw, ty, 10.0);
            m.pitch = rotlerp(m.pitch, tp, 40.0);
        }
    } else {
        m.pitch = rotlerp(m.pitch, 0.0, 5.0);
        m.head_yaw = rotlerp(m.head_yaw, m.yaw, 10.0);
    }
    let moving = m.vel[0] * m.vel[0] + m.vel[2] * m.vel[2] > 2.5e-7;
    if moving {
        m.head_yaw = keep_within(m.head_yaw, m.yaw, 75.0);
        m.ai.stable_head = m.head_yaw;
        m.ai.stable_ticks = 0;
    } else if wrap(m.head_yaw - m.ai.stable_head).abs() > 15.0 {
        m.ai.stable_ticks = 0;
        m.ai.stable_head = m.head_yaw;
        m.yaw = keep_within(m.yaw, m.head_yaw, 75.0);
    } else {
        m.ai.stable_ticks += 1;
        if m.ai.stable_ticks > 10 {
            let f = ((m.ai.stable_ticks - 10) as f32 / 10.0).min(1.0);
            m.yaw = keep_within(m.yaw, m.head_yaw, 75.0 * (1.0 - f));
        }
    }
}

/// 狙う距離（バニラは 32 まで。独自モブは nearest_attackable_target の max_dist を 64 まで）
fn reach(d: &super::defs::MobDef) -> f32 {
    d.follow.min(if d.custom.is_some() { 64.0 } else { 32.0 })
}

/// 相手がいないとき: 歩き回る（独自モブで random_stroll が無ければ歩かない）
pub(super) fn idle_walk(m: &mut Mob, c: &mut Ctx, min_speed: f32) {
    let d = m.def();
    if d.custom.is_none() {
        look_near(m, c);
    }
    if d.custom.is_some() {
        if d.look {
            look_near(m, c);
        }
        if d.stroll <= 0.0 {
            return;
        }
    }
    wander(m, c, d.stroll.max(min_speed));
}

/// 誘う食べ物を持った人（10 ブロック以内）に付いて行く（BDS の behavior.tempt）。付いて行っていれば true。
pub(super) fn tempt(m: &mut Mob, c: &mut Ctx) -> bool {
    let d = m.def();
    let Some((items, speed)) = d.tempt.as_ref() else { return false };
    // 5 tick ごとに探し直す
    if (c.tick + m.rid) % 5 == 0 {
        let e = m.eye();
        let before = m.ai.tempted;
        m.ai.tempted = c.players.iter().filter(|p| !p.held.is_empty() && items.iter().any(|i| *i == p.held) && dist2(e, p.eye) < 100.0).min_by(|a, b| dist2(e, a.eye).total_cmp(&dist2(e, b.eye))).map(|p| p.id);
        if before.is_some() && m.ai.tempted.is_none() {
            m.ai.goal = None;
            m.ai.path.clear();
        }
        if before.is_some() != m.ai.tempted.is_some() {
            m.meta_dirty = true;
        }
    }
    let Some(p) = m.ai.tempted.and_then(|id| c.players.iter().find(|p| p.id == id)).cloned() else {
        m.ai.tempted = None;
        return false;
    };
    m.ai.look_at = Some(p.eye);
    if hdist2(m.pos, p.feet) > 2.5 * 2.5 {
        go_to(m, c, p.feet, *speed);
    } else {
        m.ai.goal = None;
        m.ai.path.clear();
    }
    true
}

/// 見回す（BDS の look_at_player・random_look_around。Java の LookAtPlayerGoal / RandomLookAroundGoal）:
/// 見ていない間 1 tick に 1/50 で、近く（動物 6・ほか 8 ブロック）に人がいればその人を 2〜4 秒、いなければ（止まっている時だけ）半分の割合で適当な向きを 1〜2 秒。
pub(super) fn look_near(m: &mut Mob, c: &mut Ctx) {
    let e = m.eye();
    // 適当な向きを見るのは止まっている間だけ（Java の RandomLookAroundGoal は歩くのと同時に動かない）
    if m.ai.look_until > m.age && m.ai.look_player.is_none() && m.ai.goal.is_some() {
        m.ai.look_until = 0;
    }
    if m.ai.look_until > m.age {
        // 見ている人を追う（離れたら終わり）
        if let Some(id) = m.ai.look_player {
            match c.players.iter().find(|p| p.id == id && dist2(e, p.eye) < 12.0 * 12.0) {
                Some(p) => m.ai.look_at = Some(p.eye),
                None => {
                    m.ai.look_until = 0;
                    m.ai.look_player = None;
                    m.ai.look_at = None;
                }
            }
        }
        return;
    }
    m.ai.look_at = None;
    m.ai.look_player = None;
    if c.rng.next() % 50 != 0 {
        return;
    }
    let range = if m.def().brain == Brain::Animal { 6.0 } else { 8.0 };
    let near = c.players.iter().filter(|p| dist2(e, p.eye) < range * range).min_by(|a, b| dist2(e, a.eye).total_cmp(&dist2(e, b.eye)));
    if let Some(p) = near {
        m.ai.look_player = Some(p.id);
        m.ai.look_at = Some(p.eye);
        m.ai.look_until = m.age + 40 + c.rng.next() % 40;
    } else if m.ai.goal.is_none() && c.rng.next() % 2 == 0 {
        let a = (c.rng.f32() * 360.0).to_radians();
        m.ai.look_at = Some([e[0] - a.sin() * 3.0, e[1], e[2] + a.cos() * 3.0]);
        m.ai.look_until = m.age + 20 + c.rng.next() % 20;
    }
}

fn enderman_extra(m: &mut Mob, c: &mut Ctx) {
    let e = m.eye();
    // 目を見られたら怒る（64 ブロック以内・かぼちゃをかぶっていない）
    if m.ai.angry_until <= m.age && (c.tick + m.rid) % 5 == 0 {
        for p in c.players.iter().filter(|p| p.targetable && !p.pumpkin) {
            let d = [e[0] - p.eye[0], e[1] - p.eye[1], e[2] - p.eye[2]];
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if l > 64.0 || l < 0.1 {
                continue;
            }
            let (yr, pr) = (p.yaw.to_radians(), p.pitch.to_radians());
            let look = [-yr.sin() * pr.cos(), -pr.sin(), yr.cos() * pr.cos()];
            let dot = (look[0] * d[0] + look[1] * d[1] + look[2] * d[2]) / l;
            if dot > 1.0 - 0.025 / l && sees(c, p.eye, e) {
                m.ai.angry_until = m.age + 500;
                m.ai.target = Some(p.id);
                m.meta_dirty = true;
                c.actions.push(Action::Sound { mob: m.rid, name: "mad" });
                break;
            }
        }
    }
    // ブロックを持ち上げる・置く（Java の EndermanTakeBlockGoal/LeaveBlockGoal: 持つのは 1 tick に 1/20、置くのは 1/2000。
    // ここでは 20 tick に 1 回だけ見る: 持つ 1 回で試す・置くは 1/100）
    if m.ai.target.is_none() && (c.tick + m.rid) % 20 == 3 {
        let b = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
        match m.carried {
            None => {
                // BDS の take_block: xz -2〜2・y 0〜3（足の 1 段下から。BDS で足の下の草ブロックも持った）
                let p = [b[0] + c.rng.range(-2, 2), b[1] + c.rng.range(-1, 2), b[2] + c.rng.range(-2, 2)];
                let h = c.t.block(c.sh, p);
                if ender_holdable(c.sh, h) {
                    c.actions.push(Action::EnderBlock { mob: m.rid, at: p, take: true });
                }
            }
            Some(_) if c.rng.range(0, 99) == 0 => {
                let p = [b[0] + c.rng.range(-1, 1), b[1] + c.rng.range(0, 2), b[2] + c.rng.range(-1, 1)];
                if c.t.block(c.sh, p) == c.sh.air && c.t.standable(c.sh, [p[0], p[1] - 1, p[2]]) {
                    c.actions.push(Action::EnderBlock { mob: m.rid, at: p, take: false });
                }
            }
            _ => {}
        }
    }
    // テレポート: 水の中・怒っていて離れている・ときどき（簡単なもの）
    if m.ai.tp_cd > 0 {
        m.ai.tp_cd -= 1;
        return;
    }
    let wet = c.t.is_water(c.sh, [e[0].floor() as i32, m.pos[1].floor() as i32, e[2].floor() as i32]);
    let far_target = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id)).is_some_and(|p| dist2(p.feet, m.pos) > 16.0 * 16.0);
    let hurt_recently = m.age < m.immune_until;
    if wet || far_target || hurt_recently || c.rng.next() % 600 == 0 {
        m.ai.tp_cd = 20;
        random_tp(m, c, [16, 8, 16]);
    }
}

/// 近くの立てる場所へ跳ぶ（エンダーマン・行動パックの minecraft:teleport）。half は箱の半分の大きさ
pub fn random_tp(m: &mut Mob, c: &mut Ctx, half: [i32; 3]) -> bool {
    {
        for _ in 0..8 {
            let x = m.pos[0].floor() as i32 + c.rng.range(-half[0], half[0]);
            let z = m.pos[2].floor() as i32 + c.rng.range(-half[2], half[2]);
            let mut y = m.pos[1].floor() as i32 + c.rng.range(-half[1], half[1]);
            let mut ok = false;
            for _ in 0..16 {
                if path::walkable(c.t, c.sh, [x, y, z], 3, true) {
                    ok = true;
                    break;
                }
                y -= 1;
            }
            if ok {
                let from = m.pos;
                m.pos = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
                m.vel = [0.0; 3];
                m.ai.path.clear();
                m.ai.goal = None;
                m.sent_pos = [f32::MAX; 3]; // 次に必ず送る
                c.actions.push(Action::Teleported { mob: m.rid, from });
                return true;
            }
        }
    }
    false
}

/// エンダーマンが持てるブロック（BDS の enderman.json の behavior.take_block の blocks）
pub fn ender_holdable(sh: &Shared, rid: u32) -> bool {
    if rid == sh.air {
        return false;
    }
    let n = crate::game::blocks::state::short(&sh.blocks, rid);
    matches!(
        n,
        "dirt" | "grass_block" | "podzol" | "coarse_dirt" | "mycelium" | "dirt_with_roots" | "moss_block" | "pale_moss_block" | "muddy_mangrove_roots" | "mud" | "sand"
            | "red_sand" | "gravel" | "brown_mushroom" | "red_mushroom" | "tnt" | "cactus" | "cactus_flower" | "clay" | "pumpkin" | "carved_pumpkin" | "melon_block"
            | "crimson_fungus" | "crimson_nylium" | "crimson_roots" | "warped_fungus" | "warped_nylium" | "warped_roots" | "dandelion" | "open_eyeblossom"
            | "closed_eyeblossom" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip" | "white_tulip" | "pink_tulip" | "oxeye_daisy"
            | "cornflower" | "lily_of_the_valley" | "wither_rose" | "torchflower" | "golden_dandelion"
    )
}

/// フロストバイトが投げる型か（出たときに 25%。番号から決めるので、保存をまたいでも同じ個体は同じ）
pub(super) fn frostbite_ranged(m: &Mob) -> bool {
    frostbite_ranged_rid(m.rid)
}

/// ドラウンドがトライデントを投げる型か（湧いたときに 25/400 = 1/16 = 6.25%。drowned.json の entity_spawned の randomize:
/// 大人 9500 のうち as_ranged_adult 25・as_adult 375、子供 425 のうち as_ranged_baby 25・as_baby 375 ... どれも 25:375。
/// wiki Drowned も「トライデントを持って湧く 6.25%」）。番号から決めるので、保存をまたいでも同じ個体は同じ（出る前に手の物を決められる）
pub(super) fn drowned_ranged_rid(rid: u64) -> bool {
    (rid.wrapping_mul(0xa24b_aed4_963e_e407) >> 40) % 16 == 0
}

/// 投げる型で、いま手にトライデントを持っているか（拾った物では投げない。wiki: In Bedrock Edition a drowned that picks up a trident only uses melee）
pub(super) fn drowned_thrower(m: &Mob, sh: &Shared) -> bool {
    m.def().id == "minecraft:drowned" && drowned_ranged_rid(m.rid) && m.equipment.as_ref().is_some_and(|e| sh.tables.name(e.id) == "minecraft:trident")
}

/// ドラウンドの泳ぐ姿（統合版の SWIMMING 印 57）を出すか。wiki Drowned (Bedrock): 水の中で、相手が上下にいる・足場のない所を
/// 追うときは泳ぎの動き。同じ高さを地面に足がついて歩くときは歩く
pub(super) fn drowned_swims(in_water: bool, has_goal: bool, on_ground: bool, dy: f32) -> bool {
    in_water && has_goal && (!on_ground || dy.abs() > 1.0)
}

/// 同じ決め方を番号から（出る前に手の物を決める: mod.rs の spawn_ex）
pub(super) fn frostbite_ranged_rid(rid: u64) -> bool {
    (rid.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) % 4 == 0
}

pub(super) fn chase_and_hit(m: &mut Mob, c: &mut Ctx, p: &PlayerView) {
    let a = m.def().attack;
    chase_and_hit_dmg(m, c, p, a);
}

/// クロスボウで撃つモブ（ピリジャー・クロスボウのピグリン。ピグリンは手の物で決まる: holds_crossbow）
pub(super) fn crossbow_mob(d: &MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:pillager" | "minecraft:piglin")
}

/// 手にクロスボウを持っているか
pub(super) fn holds_crossbow(m: &Mob, sh: &Shared) -> bool {
    m.equipment.as_ref().is_some_and(|e| sh.tables.name(e.id) == "minecraft:crossbow")
}

/// 剣のピグリンか（出たときに半分。番号から決めるので、出る前に手の物を決められる: mod.rs の spawn_ex）
pub(super) fn piglin_melee_rid(rid: u64) -> bool {
    (rid.wrapping_mul(0xd6e8_feb8_6659_fd93) >> 33) % 2 == 0
}

/// 印: 使っている（込めている間・4 番）・込めてある（27 番）・狙っている（42 番）。BDS 1.26.70.3 のピリジャーで撮った（12/17）
const XB_USING: i64 = 1 << 4;
const XB_CHARGED: i64 = 1 << 27;
const XB_AIM: i64 = 1 << 42;
/// 込めるのにかかる tick・込めてから撃つまでの tick・撃ってから込め始めるまでの tick（BDS: 22・21・3。1 回 46 tick = 2.3 秒）
const XB_CHARGE: u8 = 22;
const XB_HOLD: u32 = 21;
const XB_GAP: u32 = 3;

/// クロスボウの装填と発射（12/17 運営「ピグリンの装填速度が速すぎる」。前は込めずに 1 秒ごとに撃っていた）。
/// BDS 1.26.70.3 のピリジャー: 撃つ → 3 tick → 込め始め（印 4・データ 22 が 0→127）→ 22 tick で込め終わり（手の物に chargedItem・印 27）
/// → 7 tick で印 42 → 14 tick で撃つ（手の物から chargedItem を外す）。ピグリン（クロスボウ）も 2.3〜2.9 秒おきだった
fn crossbow_tick(m: &mut Mob, c: &mut Ctx, p: &PlayerView, can_shoot: bool) {
    if !m.ai.xb_loaded {
        if m.ai.xb == 0 {
            if m.ai.attack_cd == 0 {
                m.ai.xb = 1;
                m.ai.x.lo |= XB_USING;
                m.meta_dirty = true;
            }
        } else {
            m.ai.xb += 1;
            m.meta_dirty = true;
            if m.ai.xb >= XB_CHARGE {
                m.ai.xb = 0;
                m.ai.xb_loaded = true;
                m.ai.xb_send = true;
                m.ai.x.lo = (m.ai.x.lo & !XB_USING) | XB_CHARGED;
                m.ai.attack_cd = XB_HOLD;
            }
        }
        return;
    }
    if m.ai.attack_cd <= XB_HOLD - 7 && m.ai.x.lo & XB_AIM == 0 {
        m.ai.x.lo |= XB_AIM;
        m.meta_dirty = true;
    }
    if m.ai.attack_cd == 0 && can_shoot {
        m.ai.xb_loaded = false;
        m.ai.xb_send = true;
        m.ai.x.lo &= !(XB_CHARGED | XB_AIM);
        m.meta_dirty = true;
        m.ai.attack_cd = XB_GAP;
        c.actions.push(Action::Shoot { mob: m.rid, to: [p.feet[0], p.feet[1] + 1.0, p.feet[2]] });
    }
}

pub(super) fn chase_and_hit_dmg(m: &mut Mob, c: &mut Ctx, p: &PlayerView, dmg: f32) {
    let d = m.def();
    m.ai.look_at = Some(p.eye);
    // melee_box_attack の届く範囲: 自分の箱を横に 0.8（horizontal_reach の既定）広げて、相手（人の幅 0.6）の箱と重なるか。
    // 丸ではなく四角（x と z を別々に比べる）。BDS 1.26.70.3 で鈍化 255 のモブを置いて測った（12/13）:
    // アイアンゴーレム（幅 1.4）は正面 1.80 で当たり 1.82 で当たらない・斜め 1.7/1.7（2.4）で当たる、ゾグリン（幅 1.4・高さ 1.4）も 1.80/1.85、
    // ウィザースケルトン（0.72）は 1.45/1.5、ゾンビ（0.6）は 1.35/1.42。12/13 までは丸く 幅/2 + 1.3 で、ゴーレムは 2.0 まで届いていた
    // スライム・マグマキューブは area_attack（damage_range 0.15・BDS slime.json）: 体に触れたときだけ。0.8 も広げると離れた所から連続で殴っていた（12/16 運営）
    let reach = if super::slime::is_slime(m) { d.width / 2.0 + 0.15 + p.half } else { d.width / 2.0 + 0.8 + p.half };
    let h = hdist2(m.pos, p.feet).sqrt();
    let vy = p.feet[1] - m.pos[1];
    if (p.feet[0] - m.pos[0]).abs() <= reach && (p.feet[2] - m.pos[2]).abs() <= reach && vy > -1.5 && vy < d.height.max(1.5) {
        if m.ai.attack_cd == 0 && dmg > 0.0 {
            m.ai.attack_cd = super::more::melee_cd(m);
            m.ai.x.leapt = false;
            c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg });
            // melee_box_attack の on_attack（独自モブ。攻撃の絵を出す property を数え上げるものなど）
            if let Some(e) = &d.on_attack {
                m.pending.push(e.clone());
            }
        }
        m.ai.goal = None;
        m.ai.path.clear();
        return;
    }
    // モブに乗っている（ジョッキー・ラヴェジャーの襲撃者）: 自分では歩かない（道も探さない。動かすのは乗り物）
    if m.mount.is_some() {
        return;
    }
    // クモは 2〜4 ブロックで飛びかかる
    if d.brain == Brain::Spider && m.on_ground && h < 4.0 && h > 2.0 && c.rng.next() % 10 == 0 {
        let (dx, dz) = ((p.feet[0] - m.pos[0]) / h, (p.feet[2] - m.pos[2]) / h);
        m.vel = [dx * 0.4, 0.4, dz * 0.4];
    }
    let speed = if d.brain == Brain::Enderman { d.angry_speed / d.speed.max(0.01) } else { d.melee_speed };
    go_to(m, c, p.feet, speed);
}

/// ランダムに歩き回る（BDS の random_stroll: 止まっている間 1 tick に 1/120 で、横 10・縦 7 の中から選ぶ。Java の RandomStrollGoal と同じ）。
pub(super) fn wander(m: &mut Mob, c: &mut Ctx, speed: f32) {
    if m.ai.goal.is_some() || m.ai.next_think > m.age {
        return;
    }
    if c.rng.next() % 120 != 0 {
        return;
    }
    let (r, ry) = stroll_dist(&m.def().id);
    if let Some(pt) = random_spot(m, c, r, ry) {
        stroll_to(m, c, pt, speed);
    }
}

/// 歩き回り・逃げの行き先へ。avoid_damage_blocks のモブは、着けない行き先への途中までの道が、ベリー・サボテン・焚き火のそばで終わるなら歩き出さない
/// （BDS 1.26.70.3 12/23 bp/Karo1223MhK: 茂みの列にはさまれた 1〜2 マスの通りの牛、1〜4 マスの通りの馬・ゴーレムは、1200 tick で 1 歩も動かない。
/// 通りの外に着ける所が無いだけで、通りの中はどこも茂みのそば。前は通りの中を行き来して傷ついた）
pub(super) fn stroll_to(m: &mut Mob, c: &mut Ctx, pt: [f32; 3], speed: f32) {
    // 取り消した後 10 tick は探さない（逃げている間は毎 tick ここへ来る。go_to の探し直しと同じ間隔）
    if m.age < m.ai.path_at {
        return;
    }
    go_to(m, c, pt, speed);
    m.ai.stroll_goal = Some(pt);
    if m.def().flies || !path::avoids_harm(m.def()) {
        return;
    }
    let wide = path::wide_of(super::body_box(m).0);
    let goal = path::node_of(pt, wide);
    if m.ai.path_goal == Some(goal) && m.ai.path.last().is_some_and(|&e| e != goal && path::with_berry(path::berry_ok(m.def()), || path::near_prickly(c.t, c.sh, e, wide))) {
        m.ai.goal = None;
        m.ai.path_goal = None;
        m.ai.path.clear();
        m.ai.path_nocut.clear();
        m.ai.path_at = m.age + 10;
    }
}

/// random_stroll の xz_dist・y_dist が既定（10・7）と違うモブ（BDS 1.26.66 の vanilla の entities を調べた）。
/// ウサギは 2・1: 前は 10・7 で遠くまで跳ね続けた（12/18 #1545 資源2「ウサギが無駄に飛び跳ねている」。BDS 1.26.70.3 で
/// 人から 17 離したウサギは 30 秒で 2 回・7 ブロック、KDS は 14 回・54 ブロック跳ねていた）
fn stroll_dist(id: &str) -> (i32, i32) {
    match id {
        "minecraft:rabbit" => (2, 1),
        _ => (10, 7),
    }
}

/// 離れる（Java の DefaultRandomPos.getPosAway: 相手から遠くなる所を 10 回の中から選ぶ）。
pub(super) fn flee(m: &mut Mob, c: &mut Ctx, from: [f32; 3], speed: f32) {
    if let Some((g, _)) = m.ai.goal {
        if dist2(g, from) > dist2(m.pos, from) && hdist2(g, m.pos) > 1.0 {
            m.ai.goal = Some((g, speed));
            return;
        }
    }
    let here = hdist2(m.pos, from);
    let mut best: Option<([f32; 3], f32)> = None;
    for _ in 0..4 {
        if let Some(pt) = random_spot(m, c, 16, 7) {
            let d = hdist2(pt, from);
            if d > here && best.is_none_or(|b| d > b.1) {
                best = Some((pt, d));
            }
        }
    }
    match best {
        Some((pt, _)) => go_to(m, c, pt, speed),
        None => {
            // 選べなければ相手と反対へまっすぐ
            let (dx, dz) = (m.pos[0] - from[0], m.pos[2] - from[2]);
            let l = (dx * dx + dz * dz).sqrt().max(0.01);
            go_to(m, c, [m.pos[0] + dx / l * 6.0, m.pos[1], m.pos[2] + dz / l * 6.0], speed);
        }
    }
}

/// 行き先の候補（Java の LandRandomPos: 10 回選び、固い所なら上へ出し、下が立てる所だけ。動物は草の上を好む）。
pub(super) fn random_spot(m: &Mob, c: &mut Ctx, r: i32, ry: i32) -> Option<[f32; 3]> {
    let d = m.def();
    if d.flies {
        // 飛ぶもの: 空いている所ならどこでも（高さは ±3）
        for _ in 0..4 {
            let p = [m.pos[0].floor() as i32 + c.rng.range(-r, r), m.pos[1].floor() as i32 + c.rng.range(-3, 3), m.pos[2].floor() as i32 + c.rng.range(-r, r)];
            // ハチは水の中を行き先にしない（息が 0 で、すぐ溺れる。newmob.rs の bee）
            if c.t.boxes(c.sh, p).is_empty() && !(d.special == super::newmob::Special::Bee && c.t.is_water(c.sh, p)) {
                return Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
            }
        }
        return None;
    }
    let tall = (m.size().1.ceil() as i32).clamp(1, 3);
    let animal = d.brain == Brain::Animal;
    let (wide, harm) = (path::wide_of(super::body_box(m).0), path::avoids_harm(d));
    let mut best: Option<([i32; 3], i32)> = None;
    for _ in 0..10 {
        let x = m.pos[0].floor() as i32 + c.rng.range(-r, r);
        let z = m.pos[2].floor() as i32 + c.rng.range(-r, r);
        let mut y = m.pos[1].floor() as i32 + c.rng.range(-ry, ry);
        // 固い所なら上へ出す（8 段まで）
        let mut n = 0;
        while !c.t.passable(c.sh, [x, y, z]) && n < 8 {
            y += 1;
            n += 1;
        }
        if !path::with_berry(path::berry_ok(d), || path::stroll_ok(c.t, c.sh, [x, y, z], tall, wide, harm)) || c.t.is_water(c.sh, [x, y, z]) {
            continue;
        }
        // 柵の上は選ばない
        if c.t.boxes(c.sh, [x, y - 1, z]).iter().any(|b| b[4] > 1.0) {
            continue;
        }
        let score = if animal && c.sh.blocks.by_hash(c.t.block(c.sh, [x, y - 1, z])).is_some_and(|b| b.name == "minecraft:grass_block") { 10 } else { 0 };
        if best.is_none_or(|b| score > b.1) {
            best = Some(([x, y, z], score));
        }
    }
    best.map(|(p, _)| [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5])
}

/// 道の点に「着いた」とみなす横のずれ（Java の maxDistanceToWaypoint）
fn waypoint_reach(width: f32) -> f32 {
    if width > 0.75 { width / 2.0 } else { 0.75 - width / 2.0 }
}

/// そこへ向かう（道を探す）。追いかけている時は 4〜10 tick ごと（遠いと延ばす）に道を探し直す（Java の MeleeAttackGoal）。
pub(super) fn go_to(m: &mut Mob, c: &mut Ctx, to: [f32; 3], speed: f32) {
    let d = m.def();
    // 道の点は体の幅のマスの四角の角（幅 1 なら今までどおり floor。path::node_of）
    let (bw, bh) = super::body_box(m);
    let wide = path::wide_of(bw);
    let goal_b = path::node_of(to, wide);
    m.ai.goal = Some((to, speed));
    if d.flies {
        // 飛ぶもの: 道を探さずまっすぐ
        m.ai.path.clear();
        return;
    }
    let chasing = m.ai.target.is_some();
    // 追いかけている時、近くて同じ高さならまっすぐ（相手にぶつかる）
    if chasing && hdist2(m.pos, to) < 4.0 && (to[1] - m.pos[1]).abs() < 1.0 {
        m.ai.path.clear();
        m.ai.path_goal = None;
        return;
    }
    let need = match m.ai.path_goal {
        None => true,
        Some(g) if g == goal_b => chasing && m.ai.path.is_empty() && m.age >= m.ai.path_at + 20,
        Some(_) if chasing => {
            let d2 = dist2(m.pos, to);
            let wait = 4 + (m.rid % 7) + if d2 > 32.0 * 32.0 { 10 } else if d2 > 16.0 * 16.0 { 5 } else { 0 };
            m.age >= m.ai.path_at + wait
        }
        // 動く相手（親・恋の相手・ゴーレムの見回り）は 10 tick ごと
        Some(_) => m.ai.path.is_empty() || m.age >= m.ai.path_at + 10,
    };
    if need && *c.path_budget > 0 {
        *c.path_budget -= 1;
        let mut start = path::node_of(m.pos, wide);
        // 水面に浮いている（足が水のブロックの上）: 水のブロックから探す（空の所からは道が作れず、岸へ向かえなかった）
        if !c.t.is_water(c.sh, start) && c.t.is_water(c.sh, [start[0], start[1] - 1, start[2]]) {
            start[1] -= 1;
        }
        // 村人は木の扉を通る道も探す（通る前に vdoor.rs が開ける）
        // 水を嫌うモブも、水の中にいる間は水の中を通って岸へ向かう（Java は陸のモブにも水の費用 8 で道を作る）
        let avoid = d.avoid_water && m.ai.target.is_none() && !c.t.is_water(c.sh, start);
        // 調べる数: Java は follow_range×16。重くならないよう 64〜400
        let max_nodes = ((d.follow.min(32.0) * 16.0) as usize).clamp(64, 400);
        // 行動パックのモブは navigation の値で（扉を開ける・日向・水面・溶岩・避けるブロック）。壊すのは door_break.rs
        let nav = d.bpx.as_deref().and_then(|x| x.navx);
        let doors = m.vl.is_some() || nav.is_some_and(|n| n.can_open_doors) || d.bpx.as_deref().is_some_and(|x| x.door_goals().0.is_some() || x.open_door == Some(true)) || (chasing || m.ai.x.prey.is_some()) && super::door_break::can_break(m, c.sh).is_some();
        let opts = nav.map(|n| path::Opts::of(&n, c.sky >= 12 && n.avoid_sun));
        let pref = d.bpx.as_deref().and_then(|x| x.parts.pref_path.as_ref());
        let nodes = path::with_pref(pref, || path::with_opts(opts, || path::with_doors(doors, || path::with_harm(path::avoids_harm(d), || path::with_berry(path::berry_ok(d), || path::with_wide(wide, || path::find_nodes(c.t, c.sh, start, goal_b, bh.ceil().clamp(1.0, 3.0) as i32, avoid, max_nodes)))))));
        m.ai.path = nodes.iter().map(|n| n.p).collect();
        m.ai.path_nocut = nodes.iter().map(|n| n.nocut).collect();
        m.ai.path_goal = Some(goal_b);
        m.ai.path_at = m.age;
        m.ai.stuck_at = m.age;
        m.ai.stuck_pos = m.pos;
    }
}

/// 次の次の点へ向かってよいか（Java の PathNavigation.shouldTargetNextNodeInDirection）
fn target_next_in_direction(pos: [f32; 3], next: [i32; 3], after: [i32; 3], wide: i32) -> bool {
    let n = path::center_of(next, wide);
    let a = path::center_of(after, wide);
    if dist2(pos, n) >= 4.0 {
        return false;
    }
    let v1 = [n[0] - pos[0], n[1] - pos[1], n[2] - pos[2]];
    let v2 = [a[0] - pos[0], a[1] - pos[1], a[2] - pos[2]];
    let (d1, d2) = (v1.iter().map(|x| x * x).sum::<f32>(), v2.iter().map(|x| x * x).sum::<f32>());
    if !(d2 < d1) && !(d1 < 0.5) {
        return false;
    }
    let (l1, l2) = (d1.sqrt().max(1e-4), d2.sqrt().max(1e-4));
    (v1[0] * v2[0] + v1[1] * v2[1] + v1[2] * v2[2]) / (l1 * l2) < 0.0
}

/// 向きを target へ最大 max 度だけ回す（Java の MoveControl.rotlerp）
pub(super) fn rotlerp(from: f32, to: f32, max: f32) -> f32 {
    let mut d = (to - from) % 360.0;
    if d >= 180.0 {
        d -= 360.0;
    }
    if d < -180.0 {
        d += 360.0;
    }
    let r = from + d.clamp(-max, max);
    if r < -180.0 { r + 360.0 } else if r >= 180.0 { r - 360.0 } else { r }
}

/// 歩く（Java の PathNavigation.followThePath + MoveControl）:
/// 道の点に着いたら次へ（着いたとみなす幅は体の幅から・通り過ぎたら角を切る）、向きを 1 tick に 90 度まで回し、
/// 向いた方へ加速する（地面 0.98×s²・空中と水中 0.98×s×0.02。s = 速さ×倍率）。次の点が高ければ跳ぶ。
pub fn steer(m: &mut Mob, c: &mut Ctx, water: bool) {
    let d = m.def();
    if m.ai.stun > 0 {
        return;
    }
    // 魚・イカ・イルカは水の中では 3 次元で泳ぐ（swim_move。道は探さない）
    if water && is_swimmer(d) {
        return;
    }
    let Some((goal, mult)) = m.ai.goal else { return };
    let (bw, _) = super::body_box(m);
    let wide = path::wide_of(bw);
    let reach = waypoint_reach(bw);
    // クモ（Java の WallClimberNavigation）: 道が行き先まで届かなくても、道の終わりから行き先へまっすぐ向かい、壁は登る
    let climber = d.brain == Brain::Spider && m.ai.target.is_none() && !((m.pos[0] - goal[0]).abs() < reach && (m.pos[2] - goal[2]).abs() < reach && (m.pos[1] - goal[1]).abs() < 1.0);
    // 道の次の点（1 tick に 1 つまで進める）
    if let Some(&w) = m.ai.path.first() {
        let wp = path::center_of(w, wide);
        let at = (m.pos[0] - wp[0]).abs() < reach && (m.pos[2] - wp[2]).abs() < reach && (m.pos[1] - wp[1]).abs() < 1.0;
        let nocut = m.ai.path_nocut.len() == m.ai.path.len() && m.ai.path_nocut[0];
        let cut = !nocut && m.ai.path.len() >= 2 && target_next_in_direction(m.pos, w, m.ai.path[1], wide);
        if at || cut {
            m.ai.path.remove(0);
            if m.ai.path_nocut.len() == m.ai.path.len() + 1 {
                m.ai.path_nocut.remove(0);
            }
            if m.ai.path.is_empty() && m.ai.target.is_none() && !climber {
                // 道の終わり: 着いた（Java は道を歩き終えると止まる）
                m.ai.goal = None;
                m.ai.path_goal = None;
                return;
            }
        }
    } else if !d.flies && m.ai.target.is_none() {
        let goal_b = path::node_of(goal, wide);
        if m.ai.path_goal != Some(goal_b) {
            // まだ道を探していない行き先（life.rs などが goal だけ決めたもの）: 探す
            if m.ai.stroll_goal == Some(goal) {
                stroll_to(m, c, goal, mult);
                if m.ai.goal.is_none() {
                    return;
                }
            } else {
                go_to(m, c, goal, mult);
            }
        }
        if m.ai.path_goal != Some(goal_b) {
            // この tick は道を探す数（path_budget）が尽きて探せなかった: 待つ。前は道なしで行き先へまっすぐ歩き、壁に当たるたびに跳んでいた
            // （12/17 運営「ゾンビピグリンと村人がずっとジャンプし続ける」。モブの多い交易所・トラップで探す数が足りなくなる）
            return;
        }
        if m.ai.path.is_empty() && m.ai.path_goal == Some(goal_b) && !climber {
            // 探したが道が無い（届かない・もう着いている）: やめる
            m.ai.goal = None;
            m.ai.path_goal = None;
            return;
        }
    }
    // 詰まり（100 tick で s²×25 も動けていない）: やめる。追いかけている時は道を探し直す
    if m.age >= m.ai.stuck_at + 100 {
        let s = d.speed * mult;
        let need = (s * s * 25.0).max(0.1);
        let moved2 = hdist2(m.pos, m.ai.stuck_pos);
        m.ai.stuck_at = m.age;
        m.ai.stuck_pos = m.pos;
        if moved2 < need * need && !d.flies {
            m.ai.path.clear();
            m.ai.path_nocut.clear();
            m.ai.path_goal = None;
            if m.ai.target.is_none() {
                m.ai.goal = None;
                return;
            }
        }
    }
    let next = match m.ai.path.first() {
        Some(w) => path::center_of(*w, wide),
        None => goal,
    };
    let (dx, dz) = (next[0] - m.pos[0], next[2] - m.pos[2]);
    let l = (dx * dx + dz * dz).sqrt();
    if d.flies {
        // 飛ぶもの: 上下もまっすぐ向かう
        let dy = next[1] + 0.5 - m.pos[1];
        let l3 = (l * l + dy * dy).sqrt();
        if l3 < 0.3 {
            m.ai.goal = None;
            return;
        }
        let s = d.speed * mult * super::more::zombie_baby_speed(m) * (m.effects.movement() / 0.1);
        let v = (1.2 * 0.98 * s * s).max(0.02);
        m.vel = [dx / l3 * v, dy / l3 * v, dz / l3 * v];
        if l > 0.01 {
            // 行動パックの movement.*（fly・hover など）の max_turn があれば 1 tick にその度まで
            let to = (-dx.atan2(dz)).to_degrees();
            m.yaw = match d.bpx.as_deref().and_then(|x| x.max_turn) {
                Some(t) => rotlerp(m.yaw, to, t),
                None => to,
            };
        }
        let _ = (c, water);
        return;
    }
    if m.ai.path.is_empty() && m.ai.target.is_none() && (dx.abs() < reach && dz.abs() < reach) {
        // まっすぐ向かう行き先（道なし）に着いた
        m.ai.goal = None;
        return;
    }
    if l < 1e-3 {
        return;
    }
    // 向きを回す（1 tick に 90 度まで）→ 向いた方へ進む
    // 行動パックのモブは movement.*（basic・amphibious など）の max_turn、無ければ 90 度
    let turn = d.bpx.as_deref().and_then(|x| x.max_turn).unwrap_or(90.0);
    m.yaw = rotlerp(m.yaw, (-dx.atan2(dz)).to_degrees(), turn);
    let (fx, fz) = (-m.yaw.to_radians().sin(), m.yaw.to_radians().cos());
    let s = d.speed * mult * super::more::zombie_baby_speed(m) * (m.effects.movement() / 0.1);
    let mut a = if m.on_ground && !water { 0.98 * s * s } else { 0.98 * s * 0.02 };
    // スライム・マグマキューブは跳んだ時だけ前へ出る（地面にいる間は止まる。Java の SlimeMoveControl）。
    // 前は地面でも歩く力が掛かり、跳ばずに滑って寄ってきた（12/14 運営）
    if super::slime::is_slime(m) {
        // BDS 1.26.70.3 で tick ごとに撮った（12/14 中サイズのスライム・マグマキューブ。どちらも同じ）:
        // 跳んだ tick に横 0.48、空中は毎 tick 0.26→0.18 くらいで進み続け、着いたら止まる（1 回で約 3.8 ブロック）。
        // 空中の抵抗 0.91 に対して毎 tick 0.023 足すとこの形になる。
        if m.on_ground {
            if m.vel[1] > 0.0 {
                m.vel[0] = fx * 0.48;
                m.vel[2] = fz * 0.48;
            }
            a = 0.0;
        } else {
            a = 0.023;
        }
    }
    // 滑る地面では歩く力が弱い（Java: 0.546³ / 摩擦³）
    if m.on_ground && m.slip > 0.0 {
        a *= (0.546 / m.slip).powi(3);
    }
    m.vel[0] += fx * a;
    m.vel[2] += fz * a;
    let axolotl = d.families.iter().any(|f| f == "axolotl");
    if water && axolotl {
        // ウーパールーパーは水の中を上下にも泳ぐ（行き先の高さへ。水面へ浮き上がり続けない）
        let ty = next[1] - m.pos[1];
        if ty.abs() > 0.2 {
            m.vel[1] += ty.signum() * 0.01;
        }
    } else if water && floats(d) && c.t.is_water(c.sh, [m.pos[0].floor() as i32, (m.pos[1] + 0.6).floor() as i32, m.pos[2].floor() as i32]) {
        m.vel[1] = m.vel[1].max(0.04);
    }
    // 次の点が高く、すぐ近くなら跳ぶ（Java: 高さの差 > 段差 0.6・横の距離² < max(1, 幅)）
    let dy = next[1] - m.pos[1];
    if dy > 0.6 && dx * dx + dz * dz < d.width.max(1.0) && m.on_ground && m.ai.jump_cd == 0 {
        m.vel[1] = 0.42;
        m.ai.jump_cd = 10;
    }
    // くぼみのあるブロック（堆肥箱・大釜・ホッパー）の中にいる: 縁を跳び越えて出る。次の点が同じ高さなので上の条件では跳ばず、中で押し続けたままだった。
    // BDS 1.26.70.3 の実測（12/23 Karo1545dA）: 堆肥箱・大釜の中に置いた村人 6 人は 0〜18 秒で自分で出た。KDS は 60 秒で 1 人も出なかった（#1545 資源1 の農民）
    if d.custom.is_none() && m.on_ground && m.ai.jump_cd == 0 && m.vel[1] <= 0.0 {
        let foot = [m.pos[0].floor() as i32, (m.pos[1] + 0.01).floor() as i32, m.pos[2].floor() as i32];
        let other = next[0].floor() as i32 != foot[0] || next[2].floor() as i32 != foot[2];
        let rim = c.t.boxes(c.sh, foot).iter().map(|b| b[4]).fold(0.0f32, f32::max) - (m.pos[1] - foot[1] as f32);
        // 体の真ん中が箱の中なら、くぼみではなくブロックに埋まっている: 跳ばない（12/23 #1610: ピストンでガラスに埋めた牛・村人が
        // 跳んでガラスの上へ出ていた。BDS は埋まったまま）
        let (lx, ly, lz) = (m.pos[0] - foot[0] as f32, m.pos[1] - foot[1] as f32, m.pos[2] - foot[2] as f32);
        let buried = c.t.boxes(c.sh, foot).iter().any(|b| lx > b[0] && lx < b[3] && lz > b[2] && lz < b[5] && ly >= b[1] - 0.01 && ly < b[4] - 0.01);
        if other && !buried && rim > 0.6 && rim <= 1.0 {
            m.vel[1] = 0.42;
            m.ai.jump_cd = 10;
        }
    }
}

/// 浮くモブが水面から沈める深さ。目が水の上に出るだけ浅くする（BDS 1.26.70.3 の 4 マスの深さの水で測った 12/22: 子猫・子ギツネ・
/// 子ヤマネコも溺れない。前は大きさに関係なく 0.6 で、目の高さ 0.24 の子猫はずっと目が水の中だった）
pub(super) fn float_depth(m: &Mob, h: f32) -> f32 {
    if m.def().custom.is_some() { 0.6 } else { (h * 0.85 - 0.14).clamp(0.05, 0.6) }
}

/// 水の中で浮くか（BDS の定義 data/vanilla/1.26.66/bp/entities で behavior.float を持つ 49 種類。ゾンビ・スケルトン・ゾンビピグリン・
/// アイアンゴーレムなどは持たないので沈んで底を歩く。12/16 運営「泳げない系のモブが沈んでいかない」）。行動パックの独自モブは今までどおり浮く
pub(super) fn floats(d: &super::defs::MobDef) -> bool {
    if d.custom.is_some() || d.vehicle.is_some() {
        return true;
    }
    matches!(
        d.id.strip_prefix("minecraft:").unwrap_or(&d.id),
        "allay" | "armadillo" | "bat" | "bee" | "blaze" | "breeze" | "camel" | "camel_husk" | "cat" | "cave_spider" | "chicken" | "cow" | "creaking" | "creeper"
            | "donkey" | "enderman" | "endermite" | "evocation_illager" | "evoker" | "fox" | "ghast" | "goat" | "happy_ghast" | "horse" | "llama" | "mooshroom" | "mule"
            | "ocelot" | "panda" | "parrot" | "pig" | "pillager" | "polar_bear" | "rabbit" | "ravager" | "sheep" | "silverfish" | "sniffer" | "spider"
            | "slime" | "sulfur_cube" | "trader_llama" | "vex" | "villager" | "villager_v2" | "vindicator" | "wandering_trader" | "warden" | "witch" | "wither" | "wolf" | "zombie_horse"
    )
}

/// 水の中を泳ぐだけの生き物（魚・イカ・イルカ）。ウーパールーパー・ガーディアン・オウムガイ・カメは別に動く
pub(super) fn is_swimmer(d: &super::defs::MobDef) -> bool {
    d.custom.is_none()
        && !d.hostile
        && (d.families.iter().any(|f| f == "fish") || matches!(d.id.as_str(), "minecraft:squid" | "minecraft:glow_squid" | "minecraft:dolphin" | "minecraft:tadpole"))
}

/// 泳ぐ先を決める: 水の中の近い所（横 8・縦 4）。着いたか 8 秒たてば選び直す。水の外にいる間は何もしない（魚は跳ねるだけ）
fn swim_goal(m: &mut Mob, c: &mut Ctx) {
    if !c.t.is_water(c.sh, [m.pos[0].floor() as i32, (m.pos[1] + 0.2).floor() as i32, m.pos[2].floor() as i32]) {
        m.ai.goal = None;
        return;
    }
    let reached = m.ai.goal.is_some_and(|(g, _)| dist2(g, m.pos) < 0.6 * 0.6);
    if m.ai.goal.is_some() && !reached && (m.age + m.rid) % 160 != 0 {
        return;
    }
    for _ in 0..10 {
        let p = [m.pos[0].floor() as i32 + c.rng.range(-8, 8), m.pos[1].floor() as i32 + c.rng.range(-4, 4), m.pos[2].floor() as i32 + c.rng.range(-8, 8)];
        // 行き先とその上が水（水面から出ない）
        if c.t.is_water(c.sh, p) && c.t.is_water(c.sh, [p[0], p[1] + 1, p[2]]) {
            m.ai.goal = Some(([p[0] as f32 + 0.5, p[1] as f32 + 0.3, p[2] as f32 + 0.5], 1.0));
            return;
        }
    }
    m.ai.goal = None;
}

/// 泳ぐ: 行き先へ速さを向け直す（水の中の物理は mod.rs）
pub(super) fn swim_move(m: &mut Mob, sp: f32) {
    let Some((g, _)) = m.ai.goal else {
        return;
    };
    let (dx, dy, dz) = (g[0] - m.pos[0], g[1] - m.pos[1], g[2] - m.pos[2]);
    let l = (dx * dx + dy * dy + dz * dz).sqrt();
    if l < 0.3 {
        return;
    }
    for (i, dv) in [dx, dy, dz].into_iter().enumerate() {
        m.vel[i] += (dv / l * sp - m.vel[i]) * 0.2;
    }
    let ty = (-dx.atan2(dz)).to_degrees();
    m.yaw = rotlerp(m.yaw, ty, 12.0);
    m.head_yaw = m.yaw;
}

/// 魚などの泳ぐ速さ（1 tick）
pub(super) fn fish_speed(d: &super::defs::MobDef) -> f32 {
    (d.speed * 0.7).clamp(0.04, 0.16)
}

#[cfg(test)]
mod drowned_tests {
    use super::*;

    /// トライデントを投げる型は 1/16（6.25%。drowned.json の 25:375 と wiki Drowned）
    #[test]
    fn ranged_share_is_one_in_sixteen() {
        let n = (1..=64_000u64).filter(|&rid| drowned_ranged_rid(rid)).count();
        assert!((3600..=4400).contains(&n), "{n} / 64000");
    }

    /// 投げる型の表: トライデントが必ず 1 本・オウムガイの殻は 8%。近接の表にトライデントは無い
    #[test]
    fn ranged_table_rolls_trident() {
        let t = super::super::tables();
        let items = crate::game::items::Tables::load(&crate::data::vanilla_items());
        let ctx = super::super::defs::LootCtx { killed_by_player: false, looting: 0, on_fire: false, color: 0, difficulty: 2, luck: 0 };
        let mut rng = Rng::seeded(7);
        let (mut shells, mut rods) = (0, 0);
        for _ in 0..4000 {
            let r = t.roll("loot_tables/entities/drowned_ranged_equipment.json", &ctx, &items, &mut rng);
            assert_eq!(r.iter().filter(|s| items.name(s.id) == "minecraft:trident").count(), 1);
            shells += r.iter().filter(|s| items.name(s.id) == "minecraft:nautilus_shell").count();
            let m = t.roll("loot_tables/entities/drowned_equipment.json", &ctx, &items, &mut rng);
            assert!(m.iter().all(|s| items.name(s.id) != "minecraft:trident"));
            rods += m.iter().filter(|s| items.name(s.id) == "minecraft:fishing_rod").count();
        }
        assert!((220..=420).contains(&shells), "殻 {shells}/4000");
        assert!((90..=210).contains(&rods), "釣り竿 {rods}/4000");
    }

    /// 泳ぐ姿: 水の中で行き先があり、足が地面に着いていないか、上下に 1 マスより離れているとき
    #[test]
    fn swim_pose() {
        assert!(drowned_swims(true, true, false, 0.0));
        assert!(drowned_swims(true, true, true, 3.0));
        assert!(drowned_swims(true, true, true, -2.0));
        assert!(!drowned_swims(true, true, true, 0.3));
        assert!(!drowned_swims(true, false, false, 5.0));
        assert!(!drowned_swims(false, true, false, 5.0));
    }
}
