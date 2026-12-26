//! モブの考え（どこへ歩くか・誰を狙うか・いつ殴る/撃つ/爆発するか）と、歩く向きを速さに変える所。
//! 速さ: BDS の movement の値 s と、振る舞いの speed_multiplier m から、1 tick の歩み = 1.2×0.98×(s×m)²
//! （Java の歩くモブの式: 入力 s×m・加速 s×m・地面の摩擦 0.546 の釣り合い。ゾンビ 0.23 で約 1.2 ブロック/秒）。

use super::defs::{Brain, MobDef};
use super::newmob::Special;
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
    // 傷つけた人は、先に覚える（grudge: 遠くなったら忘れる）。オオカミ・シロクマ・パンダ・シルバーフィッシュなどは次で戻るので、前は覚えず、
    // オオカミは 60 先の人まで追った（BDS 1.26.70.3 12/24 bp/KaroRg4: 17 より先では追わない・シロクマは 53 より先・シルバーフィッシュは 13 先なら来る）
    if by.is_some() {
        m.ai.x.grudge = by;
    }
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
            if by.is_some() && !m.is_baby() && d.id == "minecraft:dolphin" {
                m.ai.target = by;
                m.ai.angry_until = m.age + 500;
                if let Some(p) = by {
                    super::critters::broadcast_anger(m.rid, p, 16.0, m.pos);
                }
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
            // minecraft:angry の duration 10・duration_delta 3（BDS 1.26.70.3 12/24 bp/KaroTg2: 141〜261 tick で忘れた）
            m.ai.angry_until = m.age + 140 + rng.next() % 121;
            if by.is_some() {
                m.ai.target = by;
            }
        }
        // 子は殴り返さずに逃げる
        _ if d.id == super::piglin::ID && m.is_baby() => super::piglin::on_hurt(m, by, rng),
        _ => {
            if by.is_some() {
                if m.ai.target != by {
                    // 殴られてすぐは殴り返さない: 飛ばされて着地してから間隔 1 つ分（BDS 1.26.70.3 12/23: ゾンビピグリンは殴られて 31 tick 後・
                    // ホグリンは 44〜46 後。前は同じ tick に殴り返した）
                    match d.id.as_str() {
                        "minecraft:zombie_pigman" => m.ai.attack_cd = m.ai.attack_cd.max(31),
                        "minecraft:hoglin" if m.ai.target.is_none() => m.ai.attack_cd = m.ai.attack_cd.max(44),
                        // 剣のピグリンは 22 tick 後（12/24 bp/KaroPg2: 殴られた者も、知らされた仲間も）
                        super::piglin::ID if m.variant == 1 => m.ai.attack_cd = m.ai.attack_cd.max(22),
                        _ => {}
                    }
                }
                m.ai.target = by;
            }
            if d.id == super::piglin::ID {
                super::piglin::on_hurt(m, by, rng);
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
            // ホグリンも 16 以内の仲間へ知らせる（hoglin.json の angry: broadcast_range 16・duration 10。BDS 1.26.70.3 12/24 bp/KaroRg4）
            if let (Some(p), true) = (by, d.id == "minecraft:hoglin" && !m.is_baby() && m.health > 0.0 && m.dead.is_none()) {
                super::critters::broadcast_anger(m.rid, p, 16.0, m.pos);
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

/// 弾の狙う点 = 体の真ん中（BDS 1.26.70.3 12/24 bp/KaroAim1）
pub(super) fn chest(p: &PlayerView) -> [f32; 3] {
    [p.feet[0], p.feet[1] + p.tall * 0.5, p.feet[2]]
}

/// 見つかりにくさ（1 = ふつう）。気づく距離に掛ける。追い続ける距離には掛けない。
/// BDS 1.26.70.3（12/24 bp/KaroVis1: 人を並べて、狙い始める距離を 0.1 刻みで読んだ）: しゃがむと 0.8・透明だと 0.7 × 防具の数 / 4（0.1 より小さくは
/// ならない）・自分と同じ種類の頭をかぶると 0.5 で、重なると掛け合わさる。頭も防具の 1 つに数え、手に持った物は数えない。ハスク・ドラウンド・
/// ストレイ・ブルート・ウィザースケルトンに効く頭は無い。前は独自モブが透明の人を見つけにくいだけで、しゃがんでも、頭をかぶっても同じだった
pub(super) fn veiled(id: &str, p: &PlayerView) -> f32 {
    let mut v = if p.sneaking { 0.8 } else { 1.0 };
    if p.invisible {
        v *= 0.7 * (p.armor as f32 / 4.0).max(0.1);
    }
    let same = match id {
        "minecraft:zombie" => 1,
        "minecraft:skeleton" => 2,
        "minecraft:creeper" => 3,
        "minecraft:piglin" => 4,
        _ => 0,
    };
    if same != 0 && p.skull == same {
        v *= 0.5;
    }
    v
}

/// かぶっているモブの頭（PlayerView::skull）
pub(super) fn skull_of(item: &str) -> u8 {
    match item.strip_prefix("minecraft:").unwrap_or(item) {
        "zombie_head" => 1,
        "skeleton_skull" => 2,
        "creeper_head" => 3,
        "piglin_head" => 4,
        "wither_skeleton_skull" => 5,
        _ => 0,
    }
}

/// 見えるか（目から目へ。見え方は physics::sees）
pub(super) fn sees(c: &mut Ctx, from: [f32; 3], to: [f32; 3]) -> bool {
    super::physics::sees(c.t, c.sh, from, to)
}

/// 撃つ相手が見えているか。線を引くのは 4 tick おきで、間は前の答え。前は間の 3 tick を「見える」と数えていて、壁の向こうへも撃っていた
/// （BDS 1.26.70.3 12/24 bp/KaroAim1: 壁で仕切った隣の人を狙ったウィッチは、21 秒の間 1 本も投げなかった）
pub(super) fn seen(m: &mut Mob, c: &mut Ctx, to: [f32; 3]) -> bool {
    if (c.tick + m.rid) % 4 == 0 {
        m.ai.x.hidden = !sees(c, m.eye(), to);
    }
    !m.ai.x.hidden
}

/// 撃つ tick だけ、seen の前の答え（3 tick 前まで）でなく、もう 1 度線を引く。壁やボーダーの柱に隠れた直後の人へ 1 本撃っていた
pub(super) fn in_view(m: &mut Mob, c: &mut Ctx, p: &PlayerView) -> bool {
    let see = sees(c, m.eye(), p.eye);
    m.ai.x.hidden = !see;
    see
}

/// 気づく人（`range` の中でいちばん近い）。距離は足元から人の目まで（BDS 1.26.70.3 12/24 bp/KaroVis1）
pub(super) fn find_player<'p>(m: &Mob, c: &mut Ctx<'p>, range: f32, must_see: bool) -> Option<&'p PlayerView> {
    let eye = m.eye();
    // ゾンビの仲間は、見つけるほうは 35（ドラウンドは 20）先まで見える。追うのは 16 までなので、見つかりにくさは 35 のほうに掛かる
    // （しゃがんだ人にも 16 で気づき、透明の人には 2.45）
    let far = if zombie_sight(m).is_some() { zombie_far(m) } else { range };
    let players = c.players;
    let mut best: Option<(&PlayerView, f32)> = None;
    // ドラウンドは相手が水の中か夜のときだけ狙う（drowned.json の nearest_attackable_target: in_water か is_daytime == false。
    // wiki Drowned: 昼は水の外の人を無視し、水に入ったときだけ襲う）。モブ相手は zhunt.rs
    let drowned_day = m.def().id == "minecraft:drowned" && super::zhunt::is_day(c.sh);
    for p in players.iter().filter(|p| p.targetable && super::piglin::may_hunt(m, p)) {
        let d2 = dist2(m.pos, p.eye);
        let r = (far * veiled(&m.def().id, p)).min(range);
        if d2 > r * r || best.is_some_and(|b| b.1 <= d2) {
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
    // ラヴェジャーの気絶と咆哮の間は動かない（ravager.rs）
    if super::ravager::dazed(m) {
        return;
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
    calm(m);
    grudge_far(m, c);
    // 陸に上がった魚・イルカ・オタマジャクシは跳ねるだけ
    if let Some(f) = d.signs.flop.filter(|_| m.mount.is_none() && !super::physics::in_water(c.t, c.sh, m.pos, m.size().1)) {
        m.ai.goal = None;
        m.ai.path.clear();
        if m.on_ground {
            let at = m.pos;
            flop(m, c, f.up, f.side);
            c.actions.push(Action::Noise { mob: m.rid, name: "flop", at, named: true });
        }
        face(m);
        return;
    }
    // 襲撃に勝った襲撃者（raider.rs）
    if super::raider::cheering(m, c) {
        face(m);
        return;
    }
    if super::axolotl::think(m, c) || super::goat::think(m, c) {
        return;
    }
    super::avoid::think(m, c);
    // 離れる（嫌いなモブと人は avoid::scan、嫌いなブロックは avoid::think が決める）
    if let Some(from) = m.ai.x.flee_from {
        let scared = m.ai.x.scared != 0;
        if m.ai.x.flee_until > m.age && !(scared && super::avoid::yields(m, c)) {
            if !scared || super::avoid::retreats(d) {
                m.ai.target = None;
            }
            // 声（sound_interval 2〜5 秒）。ブロックから離れる間は avoid::think が出す
            if scared && super::avoid::retreats(d) && m.ai.x.t2 <= m.age {
                m.ai.x.t2 = m.age + c.rng.range(40, 100) as u64;
                c.actions.push(Action::Sound { mob: m.rid, name: "retreat" });
            }
            let sp = m.ai.x.flee_speed;
            if flee(m, c, from, sp) {
                face(m);
                return;
            }
        }
        m.ai.x.flee_from = None;
        m.ai.x.scared = 0;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    // 取引の間は立ち止まって、その人を見る（villager_v2.json の trade_with_player は priority 2 で、逃げる〔1〕の次。水の中では止まらない。
    // minecraft.wiki「Villager」。前は画面を開いた時に止まるだけで、仕事場や寝床へ歩いて行った）
    if m.trade.is_some() && m.ai.panic_until <= m.age && m.on_ground && !super::vlife::is_sleeping(m) {
        if let Some(p) = c.players.iter().find(|p| p.trading == Some(m.rid) && dist2(p.feet, m.pos) <= 8.0 * 8.0) {
            m.ai.goal = None;
            m.ai.path.clear();
            m.ai.look_at = Some(p.eye);
            face(m);
            return;
        }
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
    // ピグリン（piglin.rs）: 落ちている金を取りに行くのは、人を襲うより先
    if d.id == super::piglin::ID && super::piglin::think(m, c) {
        face(m);
        return;
    }
    let target = m.ai.target.and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable && super::piglin::may_hunt(m, p))).cloned();
    if m.ai.target.is_some() && target.is_none() {
        m.ai.target = None;
        m.ai.goal = None;
        m.ai.path.clear();
    }
    // 遠くなった・見えないまま時間がたった人は忘れる
    let target = match target {
        Some(p) if lost(m, c, &p) => {
            m.ai.target = None;
            m.ai.goal = None;
            m.ai.path.clear();
            None
        }
        t => t,
    };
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
    // ウィッチ: 薬を飲んでいる間は動かず、投げない（witch.rs）
    if d.id == super::witch::ID && super::witch::think(m, c, target.as_ref()) {
        face(m);
        return;
    }
    // エヴォーカー: 近づかず、人から離れる。呪文は evoker::spell
    if d.id == super::evoker::ID {
        super::evoker::think(m, c, target);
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
            if m.ai.target.is_none() && m.ai.x.no_hunt <= m.age && hostile_now && !d.retaliate && (first_scan || (m.age > 6 && (c.tick + m.rid) % 10 == 0)) && !(d.brain == Brain::Spider && m.ai.angry_until <= m.age && c.rng.next() % 20 != 0) {
                if let Some(p) = find_player(m, c, reach(m), d.must_see) {
                    m.ai.target = Some(p.id);
                    // 狙ってすぐは殴らない（BDS 1.26.70.3: 出てすぐ届く所に人がいても、ゾンビ・ハスクは 0.3 秒で狙い 0.9〜1.05 秒で初めて殴る。
                    // ウィザースケルトンは 0.9〜1.15 秒。12/13 測った。12/13 までは狙った tick に殴っていた）
                    if d.brain == Brain::Melee {
                        let wait = first_throw(m, c, dist2(m.eye(), p.eye).sqrt()).unwrap_or(super::more::first_hit(m));
                        m.ai.attack_cd = m.ai.attack_cd.max(wait);
                    }
                }
            }
            match (target, hostile_now) {
                // フロストバイトの 4 体に 1 体は氷の玉を投げる型（bp: as_ranged_* が 25%）。5 マスより遠いと投げ、3 マスより近いと殴る
                // （target_nearby_sensor の inside 3・outside 5。間は前のまま）。投げる間隔は 1〜2 秒・16 マスまで
                (Some(p), true) if d.id == "minecraft:frostbite" && frostbite_ranged(m) && {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    let was = m.ai.x.props2[0];
                    if dist > 5.0 {
                        m.ai.x.props2[0] = 1;
                    } else if dist < 3.0 {
                        m.ai.x.props2[0] = 0;
                    }
                    // 見た目の property（newmob::props）を送り直す。投げ始めは、投げる間隔 1 回ぶん待つ（first_throw）
                    if was != m.ai.x.props2[0] {
                        m.meta_dirty = true;
                        m.ai.attack_cd = m.ai.attack_cd.max(first_throw(m, c, dist).unwrap_or(0));
                    }
                    m.ai.x.props2[0] == 1
                } => {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    go_to(m, c, p.feet, 1.0);
                    if dist <= 16.0 && m.ai.attack_cd == 0 && sees(c, m.eye(), p.eye) {
                        m.ai.attack_cd = shot_gap(d, c, dist) + 1;
                        c.actions.push(Action::Shoot { mob: m.rid, to: chest(&p) });
                    }
                }
                // トライデントを持って湧いたドラウンド（6.25%）は、5 マスより遠いと投げ、3 マスより近いと殴る（target_nearby_sensor の
                // inside 3・outside 5。間は前のまま）。投げる間隔は 1〜3 秒・10 マスまで（drowned.json の ranged_mode: ranged_attack の
                // attack_interval 1〜3・attack_range 0〜10・shooter thrown_trident）。遠ければ近づく
                (Some(p), true) if drowned_thrower(m, c.sh) && {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    if dist > 5.0 {
                        if m.ai.x.props2[0] != 0 {
                            m.ai.attack_cd = m.ai.attack_cd.max(shot_gap(d, c, dist));
                        }
                        m.ai.x.props2[0] = 0;
                    } else if dist < 3.0 {
                        m.ai.x.props2[0] = 1;
                        m.ai.x.sight = 0;
                    }
                    m.ai.x.props2[0] == 0
                } => {
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    let clear = sees(c, m.eye(), p.eye);
                    close_in(m, c, &p, 10.0, clear, false);
                    if dist <= 10.0 && clear && m.ai.attack_cd == 0 {
                        m.ai.attack_cd = shot_gap(d, c, dist) + 1;
                        c.actions.push(Action::Shoot { mob: m.rid, to: chest(&p) });
                    }
                }
                (Some(p), true) if d.signs.bite => super::ravager::fight(m, c, &p),
                (Some(p), true) => chase_and_hit(m, c, &p),
                (Some(_), false) if d.brain == Brain::Spider => {
                    m.ai.target = None;
                }
                // ゾンビの仲間が村人などを追っている（zhunt.rs が goal を置く）: 歩き回らずにそこへ
                (None, _) if m.ai.x.prey.is_some() && m.ai.goal.is_some() => {
                    let (to, sp) = m.ai.goal.unwrap();
                    go_to(m, c, to, sp);
                }
                // カメの卵を踏みに行く（crops.rs の stomp_tick が選ぶ）
                (None, _) if m.ai.x.egg.is_some() => super::crops::stomp(m, c),
                _ => {
                    // 燃えているドラウンドは日陰へ・ヴィンディケーターの巡回の隊長（raider.rs）
                    if !super::raider::shade(m, c) && !super::raider::patrol(m, c) {
                        idle_walk(m, c, 0.8);
                    }
                }
            }
            // スライム・マグマキューブは跳んで進む（slime.rs）
            if super::slime::is_slime(m) {
                super::slime::hop(m, c.rng);
            }
        }
        Brain::Ranged => {
            if m.ai.target.is_none() && (c.tick + m.rid) % 10 == 0 {
                if let Some(p) = find_player(m, c, reach(m), d.must_see) {
                    m.ai.target = Some(p.id);
                    // 見つけてすぐには撃たない: BDS は狙ってから attack_interval（スケルトン 3 秒）たって 1 本目（12/8 BDS で撮った: 見つけて 3.0 秒）
                    if crossbow_mob(d) {
                        // BDS 1.26.70.3: ピリジャーは出て 5 tick で込め始め、1 本目は 2.6 秒（12/17 撮った）
                        m.ai.attack_cd = m.ai.attack_cd.max(5);
                    } else if d.id == super::blaze::ID {
                        m.ai.attack_cd = super::blaze::first();
                    } else if m.ai.attack_cd == 0 && d.id != super::ghast::ID {
                        m.ai.attack_cd = shot_gap(d, c, dist2(m.eye(), p.eye).sqrt()) + FIRST;
                    }
                    m.ai.x.sight = 0;
                    m.ai.x.hidden = !d.must_see && !sees(c, m.eye(), p.eye);
                }
            }
            // 弓が無い・水の中では殴る（melee_mode。raider.rs）
            let bare = if target.is_some() { super::raider::bare(m, c) } else { None };
            match target {
                Some(p) if bare.is_some() => {
                    if m.ai.xb > 0 {
                        lower(m);
                    }
                    super::raider::hit_bare(m, c, &p, bare.unwrap_or(0.0));
                }
                Some(p) if d.id == super::ghast::ID => super::ghast::fight(m, c, &p),
                None if d.id == super::ghast::ID => super::ghast::calm(m, c),
                Some(p) if d.id == super::blaze::ID => super::blaze::fight(m, c, &p),
                // 子どものピグリンは武器を持たず、襲わない（minecraft.wiki: Baby piglins never spawn with weapons）
                Some(_) if d.id == "minecraft:piglin" && m.is_baby() => idle_walk(m, c, 1.0),
                Some(p) if d.id == "minecraft:piglin" && !holds_crossbow(m, c.sh) => {
                    // 金の剣のピグリン（BE の piglin は攻撃 5＋金の剣 4 = 普通 9。minecraft.wiki: 簡単 5.5・普通 9・難しい 13.5）
                    chase_and_hit_dmg(m, c, &p, 5.0);
                }
                Some(p) => {
                    let range = d.ranged.as_ref().map_or(0.0, |r| r.3);
                    let dist = dist2(m.eye(), p.eye).sqrt();
                    m.ai.look_at = Some(p.eye);
                    let see = seen(m, c, p.eye);
                    close_in(m, c, &p, range, see, crossbow_mob(d) && !m.ai.xb_loaded);
                    if crossbow_mob(d) {
                        crossbow_tick(m, c, &p, dist <= range && see);
                    } else if dist <= range && see && m.ai.attack_cd == 0 && in_view(m, c, &p) {
                        m.ai.attack_cd = shot_gap(d, c, dist) + 1;
                        c.actions.push(Action::Shoot { mob: m.rid, to: chest(&p) });
                    }
                }
                None => {
                    // 相手がいなくなった: 込めている途中ならやめる（込め終わった矢は持ったまま）
                    if m.ai.xb > 0 {
                        lower(m);
                    }
                    if d.id == super::blaze::ID {
                        super::blaze::calm(m);
                    }
                    // 燃えていれば日陰へ（flee_sun）・巡回（raider.rs）
                    if !super::raider::shade(m, c) && !super::raider::patrol(m, c) {
                        idle_walk(m, c, 0.8);
                    }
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
                if let Some(p) = find_player(m, c, if d.custom.is_some() { reach(m) } else { d.follow.min(16.0) }, d.must_see) {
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
            // 射程（64）の中では近づかない（BDS 1.26.70.3 12/24 bp/KaroRg4: 15〜33 先の人へ 60 tick で 0〜1 しか動かず、向くだけ）
            m.ai.goal = None;
            m.ai.path.clear();
            if dist <= 64.0 && m.ai.attack_cd == 0 && sees(c, m.eye(), p.eye) {
                m.ai.attack_cd = 40;
                c.actions.push(Action::Shoot { mob: m.rid, to: chest(&p) });
            }
        }
        Brain::Animal => {
            if m.ai.panic_until > m.age {
                // 逃げる（Java の PanicGoal: 着いたら次の所を横 5・縦 4 から）
                if m.ai.goal.is_none() {
                    let pt = if super::swim::wet(m, c) { (0..10).find_map(|i| super::swim::spot(m, c, 5, 4, i > 4)) } else { random_spot(m, c, 5, 4) };
                    if let Some(pt) = pt {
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
            } else if super::strider::to_lava(m, c) {
                // 陸のストライダーは溶岩へ（strider.rs）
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
            if let Some(s) = d.swim {
                // 水の生き物: 恋の相手・食べ物を持った人（ウーパールーパー・オウムガイ。前は寄って来なかった）・親やリードの順。無ければ泳ぎ回る（swim.rs）
                if m.ai.mate.is_none() && !tempt(m, c) && m.ai.follow.is_none() && m.leash.is_none() && m.knot.is_none() && m.knot_wait.is_none() {
                    if s.looks {
                        look_near(m, c);
                    } else {
                        m.ai.look_at = None;
                    }
                    wander(m, c, 1.0);
                }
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
    // この前の tick に steer が進めた（助走のある movement.basic のモブだけ）。歩き始めは遅すぎて下の速さでは分からず、
    // 回した体を頭の方へ引き戻していた（30 → 40 → 70 度）
    let walking = m.ai.goal.is_some() && m.ai.pace > 0.0 && m.age <= m.ai.pace_at + 1;
    if let Some(l) = m.ai.look_at {
        let e = m.eye();
        let (dx, dy, dz) = (l[0] - e[0], l[1] - e[1], l[2] - e[2]);
        let h = (dx * dx + dz * dz).sqrt();
        if h > 1e-5 || dy.abs() > 1e-5 {
            let ty = (-dx.atan2(dz)).to_degrees();
            let tp = (-dy.atan2(h)).to_degrees();
            let ty = if walking { keep_within(ty, m.yaw, 75.0) } else { ty };
            m.head_yaw = rotlerp(m.head_yaw, ty, 10.0);
            m.pitch = rotlerp(m.pitch, tp, 40.0);
        }
    } else {
        m.pitch = rotlerp(m.pitch, 0.0, 5.0);
        m.head_yaw = rotlerp(m.head_yaw, m.yaw, 10.0);
    }
    let moving = m.vel[0] * m.vel[0] + m.vel[2] * m.vel[2] > 2.5e-7;
    // 撃つ敵は、足を止めたら体もすぐ頭へそろう（BDS 1.26.70.3 12/25 bp/KaroSho1: スケルトン・ストレイ・ブレイズ・ウィッチは 8 tick のうちに相手の方へ。
    // 前は 25 tick ほど 10 度ずれたまま。宙で揺れているブレイズは、体がずっと 75 度遅れていた）
    // 怒ったラマも同じ。殴られて飛んでいる間は回らない
    if !walking && m.ai.target.is_some() && m.ai.look_at.is_some() {
        let d = m.def();
        let aims = d.brain == Brain::Ranged && d.id != super::ghast::ID || d.brain == Brain::Animal && is_llama(&d.id);
        if aims && (m.on_ground || d.id == super::blaze::ID) {
            m.yaw = rotlerp(m.yaw, m.head_yaw, 30.0);
        }
    }
    if walking {
        // 体が大きく回った直後も、頭は 10 度ずつのまま（BDS 1.26.70.3 の記録: 体との差が 104 → 97、129 → 120 → 110 度と縮む。75 度へは飛ばない）
        m.ai.stable_head = m.head_yaw;
        m.ai.stable_ticks = 0;
    } else if moving {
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

/// 撃つ敵の足。続けて 1 秒見る（target_in_sight_time の既定。クロスボウのピグリンは 0.1 秒）までは、届く所（range）にいても近づき、
/// そのあと止まる。クロスボウは込めている間（still）は歩かず、込め終わるたびに近づく（BDS 1.26.70.3 12/24 bp/KaroCs3: スケルトン・ストレイ・
/// ボグド・パーチド・ウィッチは 6 先でも 13 先でも 1.73 歩いて止まり、略奪者は撃つたびに 3.4）。前は、射程の 4 分の 3 より近ければ歩かなかった。
/// 歩く長さが同じになる 19 tick で止める（12/25 bp/KaroCs3: 13 では、スケルトンの仲間とウィッチが 0.92・略奪者が 1.8 しか歩かなかった）
pub(super) fn close_in(m: &mut Mob, c: &mut Ctx, p: &PlayerView, range: f32, see: bool, still: bool) {
    let d = m.def();
    m.ai.x.sight = if see && !still { m.ai.x.sight + 1 } else { 0 };
    let walk = if d.id == "minecraft:piglin" { 2 } else { 19 };
    if d.speed > 0.0 && !still && (dist2(m.eye(), p.eye) > range * range || m.ai.x.sight <= walk) {
        go_to(m, c, p.feet, 1.0);
    } else {
        m.ai.goal = None;
        m.ai.path.clear();
    }
}

/// 次に撃つまでの tick（撃つ間はこれに 1 足した長さ: BDS 1.26.70.3 のウィッチは 61 おき）。attack_interval の min〜max は、くじではなく
/// 相手までの距離で決まる（attack_range の max で max）: 1〜3 秒・10 までのドラウンドは 5.92 先で 44・6.92 で 48・7.92 で 52 おき（12/24
/// bp/KaroCs5。前はくじ）。難易度で変わるのは、行動パックに数が 2 つ以上ある弓のモブとフロストバイトだけ（前は、どのモブも難しいで
/// 2 秒までに縮めていて、ウィッチも早かった）
fn shot_gap(d: &super::defs::MobDef, c: &Ctx, dist: f32) -> u32 {
    let r = d.ranged.as_ref();
    let (lo, hi, far) = match (d.id.strip_prefix("minecraft:").unwrap_or(""), c.difficulty) {
        ("skeleton" | "stray", 3..) => (2.0, 2.0, 15.0),
        ("bogged" | "parched", 3..) => (2.5, 2.5, 15.0),
        ("frostbite", ..=1) => (3.0, 3.0, 16.0),
        ("frostbite", 2) => (1.0, 2.0, 16.0),
        ("frostbite", _) => (0.75, 1.5, 16.0),
        ("drowned", _) => (1.0, 3.0, 10.0),
        _ => r.map_or((0.0, 0.0, 1.0), |r| (r.1, r.2, r.3)),
    };
    gap_ticks(lo, hi, dist / far.max(0.1))
}

fn gap_ticks(lo: f32, hi: f32, part: f32) -> u32 {
    ((lo + (hi - lo).max(0.0) * part.clamp(0.0, 1.0)) * 20.0).floor() as u32
}

/// 火のつく近さ（swell の start_distance）に見えている人（クリーパー。think の Brain::Exploder と同じ測り方）
pub(super) fn in_swell(m: &Mob, c: &mut Ctx) -> Option<ConnId> {
    let (at, eye, start) = (m.center(), m.eye(), m.def().swell.0);
    let players = c.players;
    players.iter().find(|p| p.targetable && dist2(at, [p.feet[0], p.feet[1] + 0.9, p.feet[2]]) <= start * start && sees(c, eye, p.eye)).map(|p| p.id)
}

/// 狙う距離（バニラは 32 まで・ブレイズだけ 48。独自モブは nearest_attackable_target の max_dist を 64 まで）
pub(super) fn reach(m: &Mob) -> f32 {
    let d = m.def();
    if let Some(r) = zombie_sight(m) {
        return r.min(zombie_far(m));
    }
    d.follow.min(match d.id.as_str() {
        _ if d.custom.is_some() => 64.0,
        "minecraft:blaze" => 48.0,
        _ => 32.0,
    })
}

/// ゾンビの仲間が気づく・追う距離。ふつうは 16（行動パックに follow_range が無い）で、3 体に 1 体は 2.0〜2.5 倍の 32〜40。
/// BDS 1.26.70.3（12/24 bp/KaroTg1・KaroRg5。狙っているかを has_target の印で読んだ）: 遠くから 1 回傷つけたゾンビピグリンが追い続けたのは、
/// 18〜30 先で 128 体中 36 体・34 先で 32 体中 2 体・38 より先では 0。離れていくと ドラウンドは 38.3・ゾンビピグリンは 39.3 で忘れ、16.7 で忘れる
/// 者のほうが多い。自分で気づくゾンビも、30 先の人を狙い続ける者と、10 tick ごとに見つけてはすぐ忘れる者に分かれる（後の者は動かない）。
/// minecraft.wiki「Zombie」の「a zombie specific bonus of up to 150%」「not applied at all if its value is 100% or lower」と同じ形
/// （0〜1.5 のくじを引き、1 を超えた時だけ足す）。前は、傷つけた人をどこまでも追った
pub(super) fn zombie_sight(m: &Mob) -> Option<f32> {
    let id = m.def().id.as_str();
    if !matches!(id, "minecraft:zombie" | "minecraft:husk" | "minecraft:drowned" | "minecraft:frostbite" | "minecraft:zombie_villager" | "minecraft:zombie_villager_v2" | "minecraft:zombie_pigman") {
        return None;
    }
    Some(16.0 * sight_bonus(m.rid))
}

/// ゾンビの仲間の、行動パックの max_dist
fn zombie_far(m: &Mob) -> f32 {
    if m.def().id == "minecraft:drowned" { 20.0 } else { 35.0 }
}

/// くじは、モブの番号から決める（同じモブは変わらない）
fn sight_bonus(rid: u64) -> f32 {
    let mut h = rid.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    let bonus = (h >> 40) as f32 / 16_777_216.0 * 1.5;
    if bonus > 1.0 { 1.0 + bonus } else { 1.0 }
}

/// 人を狙うのをやめる距離と、見えないまま忘れるまでの tick（0 = 見えなくても忘れない）。行動パックの nearest_attackable_target の、人の max_dist
/// （書いていなければ 16）と must_see_forget_duration（書いていなければ 3 秒）。気づく距離（defs.rs の follow）とは別の数で、ゾンビは 16 で気づいて 35 まで追う。
/// BDS 1.26.70.3（12/24 bp/KaroRg2: 狙わせてから人を 14〜60 先へ動かした）: ゾンビ・ハスクは 18〜35 先でも追ってきて 39 では追わず、スケルトン・クリーパー・
/// ホグリンなどは 16 までで 17 では追わず、ウィッチは 9 まで、ブレイズは 47 まで。壁でさえぎると、ハスク・スケルトンは 60〜70 tick で向くのをやめた。
/// 前は、同じ次元にいる限りどこまでも追い続けた。
/// 12/24 bp/KaroTg1（has_target の印）でも、壁でさえぎってから 62・ゾンビとドラウンドとフロストバイト 342・ヴィンディケーター 802 で、ウィッチとブリーズは
/// 860 tick の間忘れなかった
fn gives_up(id: &str) -> Option<(f32, u64)> {
    const S: u64 = 20;
    Some(match id {
        "zombie" | "frostbite" => (35.0, 17 * S),
        "husk" | "zombie_villager" | "zombie_villager_v2" => (35.0, 3 * S),
        "drowned" => (20.0, 17 * S),
        "skeleton" | "stray" | "bogged" | "parched" | "wither_skeleton" | "creeper" | "slime" | "magma_cube" | "pillager" | "ravager" | "piglin" | "hoglin" | "zoglin" | "endermite" => (16.0, 3 * S),
        // クモの怒りは 10±3 秒（spider.json の minecraft:angry の duration・duration_delta）。その間は見えなくても忘れない（見えなくしてから 172 と 223）
        "spider" | "cave_spider" => (16.0, 10 * S),
        "silverfish" => (8.0, 0),
        "witch" => (10.0, 0),
        "vindicator" => (12.0, 40 * S),
        "piglin_brute" => (12.0, 3 * S),
        "evocation_illager" => (20.0, 3 * S),
        "breeze" => (24.0, 0),
        "ghast" => (28.0, 3 * S),
        "vex" => (16.0, 3 * S),
        "blaze" => (48.0, 3 * S),
        _ => return None,
    })
}

/// 傷つけられた相手を追う距離。行動パックの hurt_by_target の entity_types の max_dist（entity_types があって数が無ければ 16）、entity_types が
/// 無ければ follow_range（無ければ 16。ゾンビの仲間は zombie_sight）。BDS 1.26.70.3（12/24 bp/KaroRg3・KaroRg4・KaroTg1: 8 先で傷つけて、人を 0.5/tick で
/// 離した）が忘れた距離: 16.5〜16.9 スケルトンの仲間・クリーパー・クモ・ホグリン・オオカミ・パンダほか、24.9 ブリーズ、40.6 ラマ 2 種、48.5 シロクマ・ブレイズ、
/// 64.5〜64.8 略奪者の仲間・ウィッチ・ピグリン・ブルート・鉄のゴーレム（golem.rs）。前は、どのモブもどこまでも追った。
/// 数の無いモブ（ハチは 70 先でも忘れない・怒りで動く物など）は None = 今までどおり
fn grudge(m: &Mob) -> Option<f32> {
    let id = &m.def().id;
    zombie_sight(m).or(match id.strip_prefix("minecraft:").unwrap_or(id) {
        "skeleton" | "stray" | "bogged" | "parched" | "wither_skeleton" | "creeper" | "slime" | "magma_cube" | "endermite" | "spider" | "cave_spider" | "hoglin" | "zoglin" | "silverfish" | "wolf" | "panda" => Some(16.0),
        "breeze" => Some(24.0),
        "llama" | "trader_llama" => Some(40.0),
        "polar_bear" | "blaze" => Some(48.0),
        "pillager" | "vindicator" | "evocation_illager" | "ravager" | "witch" | "piglin" | "piglin_brute" => Some(64.0),
        _ => None,
    })
}

/// 傷つけられて（仲間に知らされて）狙っている人が遠くなったら忘れる（grudge）。誰も狙っていなければ、傷つけられたことも忘れる（同じ人にあとで気づいた時は、
/// 気づいた時の決まり gives_up で追う）。怒っている間のゾンビピグリン・オオカミ・シルバーフィッシュは、忘れても人が 16 以内へ来たらまた狙う
/// （BDS 1.26.70.3 12/24 bp/KaroRg5: 遠くから傷つけられて来なかったゾンビピグリンに人が寄ると、16 以内の者はほとんどが向かって来た）
fn grudge_far(m: &mut Mob, c: &Ctx) {
    let Some(by) = m.ai.x.grudge else { return };
    let d = m.def();
    let again = m.ai.target.is_none() && m.ai.angry_until > m.age && !m.tamed && matches!(d.id.as_str(), "minecraft:zombie_pigman" | "minecraft:wolf" | "minecraft:silverfish");
    if m.ai.target != Some(by) && !again {
        m.ai.x.grudge = None;
        return;
    }
    let Some(r) = grudge(m).filter(|_| d.custom.is_none()) else { return };
    let Some(p) = c.players.iter().find(|p| p.id == by) else { return };
    let d2 = dist2(m.pos, p.eye);
    if again {
        if p.targetable && d2 <= 16.0 * 16.0 {
            m.ai.target = Some(by);
        }
    } else if d2 > (r + GRUDGE_EDGE).powi(2) {
        m.ai.target = None;
        m.ai.goal = None;
        m.ai.path.clear();
    }
}

/// 追う距離のおまけ（BDS 1.26.70.3 12/24 bp/KaroRg4: 人から 16.2 の仲間のオオカミ・ホグリン・シルバーフィッシュは来て、18 の仲間は来ない。
/// 離れて忘れた距離も 16.5〜16.9・24.9・48.5・64.5〜64.8）
const GRUDGE_EDGE: f32 = 0.5;

/// ゾンビピグリンの怒りは、傷つけられて（仲間に知らされて）から 25 秒で終わる（minecraft:angry の duration 25 → calm_event）。
/// BDS 1.26.70.3 12/24（bp/KaroTg2）: 傷つけた人が目の前に見えたままでも、501 tick 後に狙うのをやめて、そのあとも狙わなかった。
/// 前は終わりが無く、見失うまでずっと追って来た（オオカミは tame.rs、ラマ・クモは下で、前から時間で終わる）
fn calm(m: &mut Mob) {
    if m.ai.angry_until > m.age || m.ai.target.is_none() || m.def().id != "minecraft:zombie_pigman" {
        return;
    }
    m.ai.target = None;
    m.ai.x.grudge = None;
    m.ai.goal = None;
    m.ai.path.clear();
}

/// 狙っている人を見失ったか（gives_up）。見えるかは 5 tick ごとに見る
fn lost(m: &mut Mob, c: &mut Ctx, p: &PlayerView) -> bool {
    let d = m.def();
    if d.custom.is_some() {
        return false;
    }
    let id = d.id.strip_prefix("minecraft:").unwrap_or(&d.id);
    let Some((mut far, mut forget)) = gives_up(id) else { return false };
    if let Some(r) = zombie_sight(m) {
        far = far.min(r);
    }
    // 傷つけられた相手は、見えなくても忘れない（hurt_by_target に must_see は無い。BDS 1.26.70.3 12/24 bp/KaroTg1: 壁で隠れて 860 tick の間）。遠さは
    // grudge_far が見る。人を狙うほうが hurt_by_target より先のクリーパー・エンダーマイトと、怒りの短いクモだけは忘れる（62・62・223 tick。
    // ホグリンとゾグリンは 150）
    if m.ai.x.grudge == Some(p.id) && grudge(m).is_some() {
        match id {
            // 忘れはしないが、見えないまま BLIND たつと向くのをやめる（out_of_mind）
            "zombie" | "husk" | "vindicator" => {
                if m.ai.x.seen_by != p.id || m.ai.x.seen_at == 0 || (c.tick + m.rid) % 5 == 0 && sees(c, m.eye(), p.eye) {
                    (m.ai.x.seen_by, m.ai.x.seen_at) = (p.id, m.age);
                }
                return false;
            }
            "creeper" | "endermite" | "spider" | "cave_spider" => {}
            "hoglin" | "zoglin" => forget = 150,
            _ => return false,
        }
        // 遠さは grudge_far と同じ所まで（前は、知らされて来るホグリンが 16.2 先で忘れていた）
        far += GRUDGE_EDGE;
    }
    // 突いている途中のヴェックスは忘れない（41 先からでも突き切る: vex.rs）
    if super::vex::charging(m) {
        return false;
    }
    if super::piglin::stubborn(m) {
        (far, forget) = (64.0, 0);
    }
    if m.ai.x.seen_by != p.id || m.ai.x.seen_at == 0 {
        m.ai.x.seen_by = p.id;
        m.ai.x.seen_at = m.age;
    }
    if dist2(m.pos, p.eye) > far * far {
        m.ai.x.seen_at = 0;
        return true;
    }
    if forget > 0 && (c.tick + m.rid) % 5 == 0 {
        if sees(c, m.eye(), p.eye) {
            m.ai.x.seen_at = m.age;
        } else if m.age.saturating_sub(m.ai.x.seen_at) > forget {
            m.ai.x.seen_at = 0;
            return true;
        }
    }
    false
}

/// 傷つけてきた人が隠れたあと、ゾンビ・ハスク・ヴィンディケーターが向き続ける長さ（BDS 1.26.70.3 12/24 bp/KaroRg4: 220・260・250 tick）
const BLIND: u64 = 240;

/// 殴る相手がずっと見えないので、もう向かない（狙いは持ったまま。前は 900 tick たっても壁の向こうの人を向いていた）
fn out_of_mind(m: &Mob, by: ConnId) -> bool {
    m.ai.x.grudge == Some(by) && m.ai.x.seen_by == by && matches!(m.def().id.as_str(), "minecraft:zombie" | "minecraft:husk" | "minecraft:vindicator") && m.ai.x.seen_at > 0 && m.age.saturating_sub(m.ai.x.seen_at) > BLIND
}

/// 向くのをやめたあと: 時々ちがう方を見回す（壁の向こうの人は見ない）
fn look_away(m: &mut Mob, c: &mut Ctx) {
    if m.ai.look_until > m.age && m.ai.look_player.is_none() {
        return;
    }
    m.ai.look_at = None;
    m.ai.look_player = None;
    if c.rng.next() % 50 == 0 {
        let (e, a) = (m.eye(), (c.rng.f32() * 360.0).to_radians());
        m.ai.look_at = Some([e[0] - a.sin() * 3.0, e[1], e[2] + a.cos() * 3.0]);
        m.ai.look_until = m.age + 20 + c.rng.next() % 20;
    }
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

/// 誘う食べ物を持った人に付いて行く（BDS の behavior.tempt）。付いて行っていれば true。
pub(super) fn tempt(m: &mut Mob, c: &mut Ctx) -> bool {
    let d = m.def();
    let Some((items, speed)) = d.tempt.as_ref() else { return false };
    // 誘える広さ（within_radius。書いていないものは 10）
    let r = match d.special {
        Special::Bee | Special::SulfurCube => 8.0f32,
        Special::Cat | Special::Ocelot | Special::Fox | Special::HappyGhast => 16.0,
        _ => 10.0,
    };
    // 5 tick ごとに探し直す
    if (c.tick + m.rid) % 5 == 0 {
        let e = m.eye();
        let before = m.ai.tempted;
        m.ai.tempted = c.players.iter().filter(|p| !p.held.is_empty() && items.iter().any(|i| *i == p.held) && dist2(e, p.eye) < r * r).min_by(|a, b| dist2(e, a.eye).total_cmp(&dist2(e, b.eye))).map(|p| p.id);
        if before.is_some() && m.ai.tempted.is_none() {
            m.ai.goal = None;
            m.ai.path.clear();
            super::fly::settle(m); // on_stop_tempting
        }
        if before.is_some() != m.ai.tempted.is_some() {
            m.meta_dirty = true;
        }
        // 一度でも食べ物で誘った動物は、もう距離では消えない（minecraft.wiki Mob_spawning の Bedrock: 消えないモブの "tempted"。
        // BDS 1.26.70.3 12/24: 自然に湧いた牛・豚・ニワトリに 4 秒見せて 64 マス離れると、4 体とも残った。触っていない 6 体はすぐ消えた）
        if m.ai.tempted.is_some() {
            m.persistent = true;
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
    // 見る動きの無いもの（行動パックに look_at_player も random_look_around も無い）
    if matches!(m.def().special, Special::Bee | Special::Bat | Special::HappyGhast | Special::Silverfish) || m.def().id == "minecraft:endermite" {
        return;
    }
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

/// 出来事が投げる型か殴る型かを決めているか（/summon drowned ~ ~ ~ 0 0 minecraft:as_ranged_adult など）。None = 番号に任せる
pub(super) fn wants_throw(id: &str, event: Option<&str>) -> Option<bool> {
    if id == "minecraft:piglin" {
        // spawn_adult_ranged(_no_hunting) はクロスボウ・spawn_adult_melee(_no_hunting) は剣（piglin.json の ranged_unit・melee_unit。
        // BDS 1.26.70.3 12/24 bp/KaroAim1: spawn_adult_ranged で出して届く所に人がいた 6 体は、どれも矢を撃った。前は半分が剣だった）
        let e = event?.trim_start_matches("minecraft:");
        return if e.starts_with("spawn_adult_ranged") { Some(true) } else { e.starts_with("spawn_adult_melee").then_some(false) };
    }
    if !matches!(id, "minecraft:drowned" | "minecraft:frostbite") {
        return None;
    }
    match event?.trim_start_matches("minecraft:") {
        e if e.starts_with("as_ranged_") => Some(true),
        "as_adult" | "as_baby" | "as_baby_jockey" | "entity_born" => Some(false),
        _ => None,
    }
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

/// いま投げる方か（氷を投げるフロストバイト・トライデントを投げるドラウンド。近い相手は殴る: think の 5 と 3）
pub(super) fn throws(m: &Mob, sh: &Shared) -> bool {
    match m.def().id.as_str() {
        "minecraft:frostbite" => m.ai.x.props2[0] == 1 && frostbite_ranged(m),
        _ => m.ai.x.props2[0] == 0 && drowned_thrower(m, sh),
    }
}

/// 投げる型が `dist` 先の相手へ投げ始めるときの、1 本目までの待ち = 投げる間隔 1 回ぶん（弓のモブと同じ）。投げない間合いなら None。
/// BDS 1.26.70.3（12/24 bp/KaroAim1、8 先）: ドラウンドは出て 2.90 秒で 1 本目・間は 2.66 秒。フロストバイトも 6 先で 1.88 秒・間 1.54 秒。
/// 前は殴る敵の待ち（0.7 秒）で、どの遠さでも出て 1.0 秒で投げていた
fn first_throw(m: &Mob, c: &Ctx, dist: f32) -> Option<u32> {
    let throws = match m.def().id.as_str() {
        "minecraft:frostbite" => frostbite_ranged(m) && (dist > 5.0 || dist >= 3.0 && m.ai.x.props2[0] == 1),
        "minecraft:drowned" => (dist > 5.0 || dist >= 3.0 && m.ai.x.props2[0] == 0) && drowned_thrower(m, c.sh),
        _ => false,
    };
    throws.then(|| shot_gap(m.def(), c, dist) + FIRST)
}

/// 狙ってから 1 本目までは、間隔よりこれだけ長い（BDS 1.26.70.3 12/24 bp/KaroCs3・KaroAim1: スケルトン 4 種・ウィッチ・ブレイズの
/// 1 本目が 65〜88 tick。足す前の KDS は 4、4 足すと 1 ずれた）
pub(super) const FIRST: u32 = 3;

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

/// 印: 使っている（込めている間・4 番）・込めてある（27 番）。構えの 88 は look.rs
const XB_USING: i64 = 1 << 4;
const XB_CHARGED: i64 = 1 << 27;
/// 込めるのにかかる tick（xb は 1〜25）・込め終わってから撃つまでの tick。1 回 46 tick = 2.3 秒
pub(super) const XB_CHARGE: u8 = 25;
const XB_HOLD: u32 = 22;

/// クロスボウの装填と発射（12/17 運営「ピグリンの装填速度が速すぎる」。前は込めずに 1 秒ごとに撃っていた）。
/// BDS 1.26.70.3 のピリジャー（12/17・12/24 bp/KaroSn1）: 撃った tick にもう次を込め始める（印 4・データ 22 が 5・10・15 … 127。前は 3 tick 空けていた）
/// → 4・14・24 tick 目に crossbow.loading.start・middle・end（体の真ん中。種類の名前なし）→ 25 tick 目に込め終わる（手の物に chargedItem・印 27）
/// → 次の tick に手を下ろして構える（印 4 が下り、88 が立つ）→ 撃つ（手の物から chargedItem を外す）。ピグリン（クロスボウ）も 2.3〜2.9 秒おきだった
fn crossbow_tick(m: &mut Mob, c: &mut Ctx, p: &PlayerView, can_shoot: bool) {
    if !m.ai.xb_loaded {
        if m.ai.xb == 0 {
            if m.ai.attack_cd == 0 {
                draw(m);
            }
            return;
        }
        m.ai.xb += 1;
        m.meta_dirty = true;
        let sound = match m.ai.xb {
            4 => Some("crossbow.loading.start"),
            14 => Some("crossbow.loading.middle"),
            24 => Some("crossbow.loading.end"),
            _ => None,
        };
        if let Some(name) = sound {
            c.actions.push(Action::Noise { mob: m.rid, name, at: m.center(), named: false });
        }
        if m.ai.xb >= XB_CHARGE {
            m.ai.xb_loaded = true;
            m.ai.xb_send = true;
            m.ai.x.lo |= XB_CHARGED;
            m.ai.attack_cd = XB_HOLD;
        }
        return;
    }
    if m.ai.xb > 0 {
        lower(m);
    }
    if m.ai.attack_cd == 0 && can_shoot && in_view(m, c, p) {
        m.ai.xb_loaded = false;
        m.ai.xb_send = true;
        m.ai.x.lo &= !XB_CHARGED;
        draw(m);
        c.actions.push(Action::Shoot { mob: m.rid, to: chest(p) });
    }
}

/// 込め始める
fn draw(m: &mut Mob) {
    m.ai.xb = 1;
    m.ai.x.lo |= XB_USING;
    m.meta_dirty = true;
}

/// 込める手を下ろす（込め終わった次の tick・途中でやめた時）
fn lower(m: &mut Mob) {
    m.ai.xb = 0;
    m.ai.x.lo &= !XB_USING;
    m.meta_dirty = true;
}

pub(super) fn chase_and_hit_dmg(m: &mut Mob, c: &mut Ctx, p: &PlayerView, dmg: f32) {
    let d = m.def();
    if out_of_mind(m, p.id) {
        look_away(m, c);
    } else {
        m.ai.look_at = Some(p.eye);
    }
    // melee_box_attack の届く範囲: 自分の箱を横に 0.8（horizontal_reach の既定）広げて、相手（人の幅 0.6）の箱と重なるか。
    // 丸ではなく四角（x と z を別々に比べる）。BDS 1.26.70.3 で鈍化 255 のモブを置いて測った（12/13）:
    // アイアンゴーレム（幅 1.4）は正面 1.80 で当たり 1.82 で当たらない・斜め 1.7/1.7（2.4）で当たる、ゾグリン（幅 1.4・高さ 1.4）も 1.80/1.85、
    // ウィザースケルトン（0.72）は 1.45/1.5、ゾンビ（0.6）は 1.35/1.42。12/13 までは丸く 幅/2 + 1.3 で、ゴーレムは 2.0 まで届いていた
    // スライム・マグマキューブは area_attack（damage_range 0.15・BDS slime.json）: 体に触れたときだけ。0.8 も広げると離れた所から連続で殴っていた（12/16 運営）
    let reach = if super::slime::is_slime(m) { d.width / 2.0 + 0.15 + p.half } else { d.width / 2.0 + 0.8 + p.half };
    let h = hdist2(m.pos, p.feet).sqrt();
    let vy = p.feet[1] - m.pos[1];
    if (p.feet[0] - m.pos[0]).abs() <= reach && (p.feet[2] - m.pos[2]).abs() <= reach && vy > -1.5 && vy < d.height.max(1.5) && !super::physics::border_between(c.sh, m.pos, p.feet) {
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
    if let Some(k) = super::fly::of(m) {
        return super::fly::roam(m, c, k);
    }
    let swim = m.def().swim;
    if swim.is_some_and(|s| super::swim::roam(m, c, s)) || m.ai.goal.is_some() || m.ai.next_think > m.age {
        return;
    }
    // カメ・ウーパールーパー・カエルが陸を歩くのは 1 倍（random_stroll の既定）
    let speed = if swim.is_some() { speed.max(1.0) } else { speed };
    let (r, ry, every) = stroll_dist(&m.def().id);
    if c.rng.next() % every != 0 {
        return;
    }
    if let Some(pt) = random_spot(m, c, r, ry) {
        stroll_to(m, c, pt, speed);
    }
}

/// 歩き回り・逃げの行き先へ。1 歩も動けない所（柵の中・avoid_damage_blocks のモブの、茂みにはさまれた通り〔path::near_prickly〕）なら歩き出さず、
/// 10 tick は次を探さない
pub(super) fn stroll_to(m: &mut Mob, c: &mut Ctx, pt: [f32; 3], speed: f32) {
    // 取り消した後 10 tick は探さない（逃げている間は毎 tick ここへ来る。go_to の探し直しと同じ間隔）
    if m.age < m.ai.path_at {
        return;
    }
    go_to(m, c, pt, speed);
    m.ai.stroll_goal = Some(pt);
    if !m.def().flies && m.ai.path.is_empty() && m.ai.path_goal == Some(path::node_of(pt, path::wide_of(super::body_box(m).0))) {
        m.ai.goal = None;
        m.ai.path_goal = None;
        m.ai.path_at = m.age + 10;
    }
}

/// random_stroll の xz_dist・y_dist・interval が既定（10・7・120）と違うモブ（BDS 1.26.66 の vanilla の entities を調べた）。
/// ウサギは 2・1: 前は 10・7 で遠くまで跳ね続けた（12/18 #1545 資源2「ウサギが無駄に飛び跳ねている」。BDS 1.26.70.3 で
/// 人から 17 離したウサギは 30 秒で 2 回・7 ブロック、KDS は 14 回・54 ブロック跳ねていた）
fn stroll_dist(id: &str) -> (i32, i32, u64) {
    match id {
        "minecraft:rabbit" => (2, 1, 120),
        "minecraft:copper_golem" => (3, 7, 120),
        "minecraft:iron_golem" => (16, 7, 120),
        "minecraft:turtle" | "minecraft:axolotl" => (10, 7, 100),
        _ => (10, 7, 120),
    }
}

/// 離れる。true の間は、think のほかの所を飛ばす。
///
/// 嫌いなモブ・人から（avoid::scan。scared 1 = 行き先を選ぶ・2 = 走っている）: 相手と反対の側の、横 16・高さ 7 の中から選んで（avoid_target_xz・
/// avoid_target_y の既定）、着くまで走り、次の scan まで立ち止まる。選べない時と、囲まれていて 1 歩も動けない時は離れない（false）。
/// BDS 1.26.70.3（12/24 bp/KaroAv2・KaroAv3）は、着いた先が 5〜20 離れた所で、反対の側だけへ行く（Java の AvoidEntityGoal と
/// DefaultRandomPos.getPosAway と同じ形）。前は 10 の中から
///
/// 嫌いなブロックから（avoid::think。scared 0）: 横 10・高さ 7 の中。選べなければ反対へまっすぐ
pub(super) fn flee(m: &mut Mob, c: &mut Ctx, from: [f32; 3], speed: f32) -> bool {
    let d = m.def();
    let swims = d.swim.is_some_and(|s| !s.walks) || super::swim::wet(m, c);
    let (scared, wide) = (m.ai.x.scared, path::wide_of(super::body_box(m).0));
    let walks = !swims && !d.flies;
    // ほかの係（村の仕事・襲撃など）が行き先を書き換えていたら戻す
    let kept = m.ai.x.scared_to;
    if scared == 2 && m.ai.goal.is_some_and(|g| g.0 != kept) {
        m.ai.goal = Some((kept, speed));
        m.ai.path.clear();
        m.ai.path_goal = None;
    }
    if let Some((g, _)) = m.ai.goal {
        let routed = m.ai.path_goal == Some(path::node_of(g, wide));
        // 行き先まで続いていない道を歩き終えた
        let ended = scared == 2 && walks && routed && m.ai.path.is_empty();
        let left = if swims { dist2(g, m.pos) } else { hdist2(g, m.pos) };
        if left > 1.0 && !ended && (scared == 2 || dist2(g, from) > dist2(m.pos, from)) {
            if scared == 2 && walks && !routed {
                // まだ道を探せていない（path_budget の番待ち）
                go_to(m, c, g, speed);
            } else {
                m.ai.goal = Some((g, speed));
            }
            return true;
        }
    }
    if scared == 2 {
        m.ai.goal = None;
        m.ai.path.clear();
        return true;
    }
    let (here, away) = (m.pos, [m.pos[0] - from[0], m.pos[2] - from[2]]);
    let farther = |p: &[f32; 3]| dist2(*p, from) > dist2(here, from);
    let spot = if swims {
        (0..20).find_map(|i| super::swim::spot(m, c, 10, 4, i > 9).filter(|p| (p[0] - here[0]) * away[0] + (p[2] - here[2]) * away[1] > 0.0 && farther(p)))
    } else if scared == 1 {
        random_spot_away(m, c, 16, 7, Some(away)).filter(farther)
    } else {
        (0..5).find_map(|_| random_spot_away(m, c, 10, 7, Some(away)).filter(farther))
    };
    if scared == 1 {
        // 少し待ってからまた選ぶ（すぐ下で 2 にしたら、待たない）
        m.ai.x.scared = 0;
        m.ai.x.scared_at = m.age + 4;
        let Some(to) = spot else { return false };
        if swims {
            m.ai.goal = Some((to, speed));
        } else {
            go_to(m, c, to, speed);
            if walks && m.ai.path.is_empty() && m.ai.path_goal == Some(path::node_of(to, wide)) {
                // 囲まれている
                m.ai.x.scared_at = m.age + 10;
                return false;
            }
        }
        m.ai.x.scared = 2;
        m.ai.x.scared_at = m.age;
        m.ai.x.scared_to = to;
        return true;
    }
    let to = spot.unwrap_or_else(|| {
        let l = (away[0] * away[0] + away[1] * away[1]).sqrt().max(0.01);
        [here[0] + away[0] / l * 6.0, here[1], here[2] + away[1] / l * 6.0]
    });
    go_to(m, c, to, speed);
    true
}

/// 歩き回りの行き先の好み（10 個の候補のうち、値打ちのいちばん高い所へ行く。同じなら先に見つけた所）。
/// BDS 1.26.70.3 12/24 bp/KaroWd1・KaroWv1・KaroWv2: 床の半分ずつの明るさ・ブロックを変えた部屋で、50 種の行き先を数えた。
/// 暗い側と明るい側では、動物は 63 回とも明るい側、怪物は全部が暗い側。草と石では動物が 48 回中 45 回草の側・怪物と村人は半々。
/// 菌糸はムーシュルームにだけ草と同じ・真紅のナイリウムや砂はどのモブも石と同じ・水は選ぶ割合が石と同じ（避けない）
#[derive(Clone, Copy, PartialEq)]
enum Likes {
    /// なし（村人・ゴーレム・カメ・パンダなど）
    Any,
    /// 暗い所
    Dark,
    /// 草ブロックの上、無ければ明るい所
    Grass,
    /// Grass と同じで、菌糸も
    Mycelium,
    /// 溶岩の上
    Lava,
    /// 草ブロックの上だけ（行動パックの動物。前からの KDS の決まり）
    GrassOnly,
}

fn likes(d: &super::defs::MobDef) -> Likes {
    if d.custom.is_some() {
        return if d.brain == Brain::Animal { Likes::GrassOnly } else { Likes::Any };
    }
    match d.id.strip_prefix("minecraft:").unwrap_or("") {
        "blaze" | "bogged" | "breeze" | "camel_husk" | "cave_spider" | "creaking" | "creeper" | "drowned" | "enderman" | "endermite" | "evocation_illager" | "frostbite" | "husk" | "parched" | "piglin"
        | "piglin_brute" | "pillager" | "ravager" | "silverfish" | "skeleton" | "spider" | "stray" | "vindicator" | "witch" | "wither_skeleton" | "zoglin" | "zombie" | "zombie_pigman" | "zombie_villager"
        | "zombie_villager_v2" => Likes::Dark,
        "armadillo" | "camel" | "cat" | "chicken" | "cow" | "donkey" | "fox" | "frog" | "goat" | "horse" | "llama" | "mule" | "ocelot" | "pig" | "polar_bear" | "rabbit" | "sheep" | "trader_llama" | "wolf"
        | "zombie_horse" => Likes::Grass,
        "mooshroom" => Likes::Mycelium,
        "strider" => Likes::Lava,
        _ => Likes::Any,
    }
}

/// 行き先のマスの値打ち
fn worth(c: &mut Ctx, l: Likes, p: [i32; 3]) -> f32 {
    let lava = l == Likes::Lava && matches!(c.t.kind(c.sh, [p[0], p[1] - 1, p[2]]), Some(crate::game::survival::Kind::Lava));
    let on = match l {
        Likes::Grass | Likes::Mycelium | Likes::GrassOnly => c.sh.blocks.by_hash(c.t.block(c.sh, [p[0], p[1] - 1, p[2]])).map_or("", |b| b.name.as_str()),
        _ => "",
    };
    if lava || on == "minecraft:grass_block" || l == Likes::Mycelium && on == "minecraft:mycelium" {
        return 10.0;
    }
    match l {
        Likes::Dark => 0.5 - glow(c, p) / 15.0,
        Likes::Grass | Likes::Mycelium => glow(c, p) / 15.0 - 0.5,
        _ => 0.0,
    }
}

/// 行き先のマスの明るさ（0〜15。空の光は時刻と雨を引いた後）。真上の空と近くの光るブロックだけの見積もり
/// （湧きの light.rs の Light は正確だが、区画を 1 つ計算するのに 1 ms 近くかかる）
fn glow(c: &mut Ctx, p: [i32; 3]) -> f32 {
    let mut raw = 0;
    if crate::game::dim::has_sky(crate::game::dim::current()) {
        let top = c.t.sky_top(c.sh, p[0], p[2]);
        if p[1] > top {
            raw = 15;
        } else if c.t.is_water(c.sh, p) && c.t.is_water(c.sh, [p[0], top, p[2]]) {
            // 水の底: 水面からの深さの分だけ暗い
            raw = (14 - (top - p[1])).max(0);
        }
    }
    let sky = super::spawn::sky_now(raw, c.sky);
    let lit = if sky >= 15 { 0 } else { c.sh.world().map_or(0, |w| crate::game::ticking::light::block_at(c.sh, w, p)) };
    sky.max(lit as i32) as f32
}

/// 行き先の候補。BDS 1.26.70.3 の選び方（12/24 bp/KaroWd1・KaroWd2・KaroStp9: 階段状の床・柱・床下の部屋で、行き先の散らばりを数えた）:
/// 10 回、横 ±r のマスと高さ y0（床のブロックで −ry〜+ry−1）を選び、その列の、同じ高さの範囲の中で y0 にいちばん近い床（同じ近さなら低い方）。
/// 床に数えるのは path::stroll の決まりのブロックだけ（ハーフ・階段・ガラスなどは素通し）。
/// 水の底・マグマの上も選び、着けるかは見ない（着けなければ、近づける所まで歩く）。その中から likes の値打ちがいちばん高い所。
/// 前は Java の LandRandomPos（固い所なら上へ出す）で、上に屋根のある所では屋根の上ばかり選び、暗い所・明るい所の好みも無かった
pub(super) fn random_spot(m: &Mob, c: &mut Ctx, r: i32, ry: i32) -> Option<[f32; 3]> {
    random_spot_away(m, c, r, ry, None)
}

/// random_spot と同じ選び方で、away（離れる向き。横だけ）があれば、その反対の側にあたった回は捨てる（10 回のうちに数える）
pub(super) fn random_spot_away(m: &Mob, c: &mut Ctx, r: i32, ry: i32, away: Option<[f32; 2]>) -> Option<[f32; 3]> {
    let d = m.def();
    let behind = |dx: i32, dz: i32| away.is_some_and(|a| dx as f32 * a[0] + dz as f32 * a[1] < 0.0);
    if d.flies {
        // 飛ぶもの: 空いている所ならどこでも（高さは ±3）
        for _ in 0..if away.is_some() { 10 } else { 4 } {
            let (dx, dy, dz) = (c.rng.range(-r, r), c.rng.range(-3, 3), c.rng.range(-r, r));
            if behind(dx, dz) {
                continue;
            }
            let p = [m.pos[0].floor() as i32 + dx, m.pos[1].floor() as i32 + dy, m.pos[2].floor() as i32 + dz];
            // ハチは水の中を行き先にしない（息が 0 で、すぐ溺れる。newmob.rs の bee）
            if c.t.boxes(c.sh, p).is_empty() && !(d.special == super::newmob::Special::Bee && c.t.is_water(c.sh, p)) {
                return Some([p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5]);
            }
        }
        return None;
    }
    let (bw, bh) = super::body_box(m);
    let tall = (bh.ceil() as i32).clamp(1, 3);
    let (wide, harm, berry, lava, l) = (path::wide_of(bw), path::avoids_harm(d), path::berry_ok(d), path::gait_of(d, bh, false, false).lava, likes(d));
    let here = path::stand_node(m.pos, 1);
    let ry = ry.max(1);
    let (lo, hi) = (here[1] - ry + 1, here[1] + ry);
    let mut best: Option<([f32; 3], f32)> = None;
    for _ in 0..10 {
        let (dx, dz, y0) = (c.rng.range(-r, r), c.rng.range(-r, r), c.rng.range(lo, hi));
        if behind(dx, dz) {
            continue;
        }
        let (x, z) = (here[0] + dx, here[2] + dz);
        let found = (0..=hi - lo).find_map(|k| {
            [y0 - k, y0 + k].into_iter().take(if k == 0 { 1 } else { 2 }).filter(|y| (lo..=hi).contains(y)).find_map(|y| path::with_berry(berry, || path::stroll(c.t, c.sh, [x, y, z], tall, lava)).map(|f| (y, f)))
        });
        let Some((y, floor)) = found else { continue };
        // 体の真ん中は、このマスの真ん中
        let pt = [x as f32 + 0.5, y as f32 + floor, z as f32 + 0.5];
        // 心臓から出たクリーキングは、心臓から 32 の中だけ
        if !super::heart::in_home(m, pt) {
            continue;
        }
        if harm && path::with_berry(berry, || path::near_prickly(c.t, c.sh, path::node_of([pt[0], y as f32, pt[2]], wide), wide)) {
            continue;
        }
        let v = worth(c, l, [x, y, z]);
        if best.is_none_or(|b| v > b.1) {
            best = Some((pt, v));
        }
        // これより上は無い
        if v >= 10.0 || matches!(l, Likes::Any) {
            break;
        }
    }
    best.map(|b| b.0)
}

/// 道の点に「着いた」とみなす横のずれ（Java の maxDistanceToWaypoint）
pub(super) fn waypoint_reach(width: f32) -> f32 {
    if width > 0.75 { width / 2.0 } else { 0.75 - width / 2.0 }
}

/// 道を探す・まっすぐ行けるか見る時の、このモブの見方。chase = 相手・獲物を追いかけている
fn ways(m: &Mob, c: &Ctx, chase: bool) -> path::Ways {
    let d = m.def();
    let (bw, bh) = super::body_box(m);
    // 行動パックのモブは navigation の値で（扉を開ける・日向・水面・溶岩・避けるブロック）。壊すのは door_break.rs
    let nav = d.bpx.as_deref().and_then(|x| x.navx);
    path::Ways {
        pref: d.bpx.as_deref().and_then(|x| x.parts.pref_path.as_ref()),
        opts: nav.map(|n| path::Opts::of(&n, c.sky >= 12 && n.avoid_sun)),
        // 村人は木の扉を通る道も探す（通る前に vdoor.rs が開ける）
        doors: m.vl.is_some() || super::raider::opens_doors(d) || nav.is_some_and(|n| n.can_open_doors) || d.bpx.as_deref().is_some_and(|x| x.door_goals().0.is_some() || x.open_door == Some(true)) || chase && super::door_break::can_break(m, c.sh).is_some(),
        harm: path::avoids_harm(d),
        berry: path::berry_ok(d),
        wide: path::wide_of(bw),
        gait: path::gait_of(d, bh, m.effects.has(crate::game::effects::FIRE_RESISTANCE), chase),
    }
}

/// 道を探し始める点
fn start_node(m: &Mob, c: &mut Ctx, wide: i32) -> [i32; 3] {
    let mut p = if m.on_ground { path::stand_node(m.pos, wide) } else { path::node_of(m.pos, wide) };
    // 水面に浮いている（足が水のブロックの上）: 水のブロックから探す（空の所からは道が作れず、岸へ向かえなかった）
    if !c.t.is_water(c.sh, p) && c.t.is_water(c.sh, [p[0], p[1] - 1, p[2]]) {
        p[1] -= 1;
    }
    p
}

/// そこへ向かう（道を探す）。追いかけている時は 4〜10 tick ごと（遠いと延ばす）に道を探し直す（Java の MeleeAttackGoal）。
pub(super) fn go_to(m: &mut Mob, c: &mut Ctx, to: [f32; 3], speed: f32) {
    let d = m.def();
    // 道の点は体の幅のマスの四角の角（幅 1 なら今までどおり floor。path::node_of）
    let (bw, bh) = super::body_box(m);
    let wide = path::wide_of(bw);
    let tall = bh.ceil().clamp(1.0, 3.0) as i32;
    let goal_b = path::node_of(to, wide);
    m.ai.goal = Some((to, speed));
    if super::fly::of(m).is_some() {
        return; // 道は fly.rs の follow が作る
    }
    if d.flies {
        // ほかの飛ぶもの: 道を探さずまっすぐ
        m.ai.path.clear();
        return;
    }
    if super::swim::wet(m, c) {
        // 水の中の、水の生き物も（swim.rs の follow が泳ぐ）
        m.ai.path.clear();
        m.ai.path_goal = None;
        m.ai.routed = None;
        return;
    }
    let chasing = m.ai.target.is_some();
    let chase = chasing || m.ai.x.prey.is_some();
    // 追いかけている時、近くて同じ高さで、間に何も無ければまっすぐ（相手にぶつかる）
    if chasing && hdist2(m.pos, to) < 4.0 && (to[1] - m.pos[1]).abs() < 1.0 {
        let start = start_node(m, c, wide);
        if ways(m, c, chase).run(|| path::straight(c.t, c.sh, start, path::stand_node(to, wide), tall)) {
            m.ai.path.clear();
            m.ai.path_goal = None;
            m.ai.routed = None;
            return;
        }
    }
    m.ai.routed = Some(to);
    let need = match m.ai.path_goal {
        None => true,
        Some(g) if g == goal_b => chasing && m.ai.path.is_empty() && m.age >= m.ai.path_at + 20,
        Some(_) if chasing => {
            // 道を歩き終えていれば（相手が動いた）早めに
            let d2 = dist2(m.pos, to);
            let wait = if m.ai.path.is_empty() { 4 } else { 4 + (m.rid % 7) + if d2 > 32.0 * 32.0 { 10 } else if d2 > 16.0 * 16.0 { 5 } else { 0 } };
            m.age >= m.ai.path_at + wait
        }
        // 動く相手（親・恋の相手・ゴーレムの見回り）は 10 tick ごと
        Some(_) => m.ai.path.is_empty() || m.age >= m.ai.path_at + 10,
    };
    if need && *c.path_budget > 0 {
        *c.path_budget -= 1;
        let start = start_node(m, c, wide);
        // 水を嫌うモブも、水の中にいる間は水の中を通って岸へ向かう（Java は陸のモブにも水の費用 8 で道を作る）。
        // 両用のモブ（スケルトンの仲間など）はいつも通り、ほかは追いかける間と、食べ物で誘われている間だけ通る
        // （BDS 1.26.70.3 12/24 bp/KaroStp5・KaroStp6: 幅 2・深さ 1 の水を、歩き回る牛・村人・ゴーレムは 1 度も渡らず、小麦に寄る牛は渡った）
        let avoid = d.avoid_water && !path::amphibious(d) && !chase && m.ai.tempted.is_none() && !c.t.is_water(c.sh, start);
        // 調べる数: Java は follow_range×16。重くならないよう 64〜400
        let max_nodes = ((d.follow.max(if chasing { 25.0 } else { 0.0 }).min(32.0) * 16.0) as usize).clamp(64, 400);
        let nodes = ways(m, c, chase).run(|| path::find_nodes(c.t, c.sh, start, path::stand_node(to, wide), tall, avoid, max_nodes));
        m.ai.path = nodes.iter().map(|n| n.p).collect();
        m.ai.path_nocut = nodes.iter().map(|n| n.nocut).collect();
        m.ai.path_floor = nodes.iter().map(|n| n.floor).collect();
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

/// movement.basic のモブか（BDS 1.26.70.3 の behavior_packs の entities を全部見た。ここに並ぶのは fly・generic・hover・glide・jump・skip・sway・amphibious）
fn basic_move(d: &super::defs::MobDef) -> bool {
    if let Some(x) = d.bpx.as_deref() {
        return x.basic_move == Some(true);
    }
    d.custom.is_none()
        && !matches!(
            d.id.strip_prefix("minecraft:").unwrap_or(""),
            "parrot" | "drowned" | "allay" | "bee" | "happy_ghast" | "phantom" | "slime" | "magma_cube" | "sulfur_cube" | "rabbit" | "cod" | "salmon" | "tropicalfish" | "pufferfish" | "nautilus" | "zombie_nautilus"
                | "tadpole" | "guardian" | "elder_guardian" | "axolotl" | "turtle" | "frog"
        )
}

/// 1 tick に回る度（movement.* の max_turn）。basic の既定は 30（BDS 1.26.70.3 12/24 bp/KaroWk1・KaroWk2: 65 種が 30 度ずつ・ウィザー 180。前は 90 で、
/// うしろへ向き直るのが 3 倍早かった）
fn max_turn(d: &super::defs::MobDef) -> f32 {
    match d.bpx.as_deref() {
        Some(x) => x.max_turn.unwrap_or(90.0),
        None if d.id == "minecraft:wither" => 180.0,
        None if basic_move(d) => 30.0,
        None => 90.0,
    }
}

/// 助走（stride）の間に 1 tick に回る度（stride の前に呼ぶ。base = max_turn）。
/// BDS 1.26.70.3 の tick ごとの体の向き（12/24 bp/KaroWk1・KaroWk2 と 12/25 bp/KaroTurn1 のゾンビ・牛・村人、ほかの試験の記録のヤギ・ピグリン・ピリジャーほか）:
/// 歩き始めの 1 tick 目は 30 度、2〜4 tick 目は 60 度まで（135 度なら 30 → 90 → 135、180 度近くなら 30・60・60・30 ほど）。全速の途中は 30 度ずつ（うしろへ向き直るのに 6 tick）。
/// 5 tick 目からの助走と、既定の 30 でない max_turn は測っていないので base のまま
fn run_up_turn(ai: &super::Ai, age: u64, want: f32, base: f32) -> f32 {
    if base == 30.0 && !rested(ai, age) && ai.pace > 0.0 && ai.pace < want * 0.35 { 60.0 } else { base }
}

/// 前に歩いてから間が空いたか（助走は 0 から）
fn rested(ai: &super::Ai, age: u64) -> bool {
    age > ai.pace_at + if ai.target.is_some() { 40 } else { 1 }
}

/// この tick に歩く速さ（want = 速さ×倍率×効果。left = 道の最後の点までの横の距離。途中の点へ向かう間は None）。
/// BDS 1.26.70.3 で tick ごとの位置を測った（12/24 bp/KaroWk1・KaroWk2・牛・ゾンビ・村人・オオカミ・クリーパー・ニワトリ・ゴーレムほか）:
/// 歩き始めは 10 tick かけて want まで上がり（毎 tick want の 1/10）、止まると 0 から。押された・傷ついた・相手がうしろへ回った時は 0 に戻らない。
/// 最後の点の手前だけ、距離の 2 乗（0.5〜1）を掛けて遅くなる。前は 1 tick 目から全速で、着いた所でぴたりと止まった。
/// 相手がいる間に 2 秒までの止まり（殴る・道を探す番待ち）では 0 に戻さない（BDS では測っていない）
pub(super) fn stride(ai: &mut super::Ai, age: u64, want: f32, left: Option<f32>) -> f32 {
    if rested(ai, age) {
        ai.pace = 0.0;
    }
    ai.pace_at = age;
    ai.pace = (ai.pace + want / 10.0).min(want);
    ai.pace * left.map_or(1.0, |l| (l * l).clamp(0.5, 1.0))
}

/// 道の次の点（体の真ん中を置く位置。高さは床の分も）
fn next_point(ai: &super::Ai, wide: i32) -> Option<[f32; 3]> {
    let mut p = path::center_of(*ai.path.first()?, wide);
    if ai.path_floor.len() == ai.path.len() {
        p[1] += ai.path_floor[0];
    }
    Some(p)
}

/// 歩く（Java の PathNavigation.followThePath + MoveControl）:
/// 道の点に着いたら次へ（着いたとみなす幅は体の幅から・通り過ぎたら角を切る）、向きを 1 tick に max_turn 度まで回し、
/// 向いた方へ加速する（地面 0.98×s²・空中と水中 0.98×s×0.02。s = stride の速さ）。次の点が高ければ跳ぶ。
pub fn steer(m: &mut Mob, c: &mut Ctx, water: bool) {
    let d = m.def();
    if let Some(k) = super::fly::of(m) {
        super::fly::follow(m, c, k, water);
        return;
    }
    if m.ai.stun > 0 {
        // 飛ばされている間は歩かない（助走は保つ）
        m.ai.pace_at = m.age;
        return;
    }
    // 水の生き物は、水の中では行き先へまっすぐ泳ぐ（swim.rs）。歩けないもの（navigation の can_walk が false）は、陸では進まない
    if let Some(s) = d.swim.filter(|s| water || !s.walks) {
        if water {
            super::swim::follow(m, c, s);
        } else {
            m.ai.goal = None;
            m.ai.path.clear();
        }
        return;
    }
    let Some((goal, mult)) = m.ai.goal else { return };
    let (bw, _) = super::body_box(m);
    let wide = path::wide_of(bw);
    let reach = waypoint_reach(bw);
    // クモ（Java の WallClimberNavigation）: 道が行き先まで届かなくても、道の終わりから行き先へまっすぐ向かい、壁は登る
    let climber = d.brain == Brain::Spider && m.ai.target.is_none() && !((m.pos[0] - goal[0]).abs() < reach && (m.pos[2] - goal[2]).abs() < reach && (m.pos[1] - goal[1]).abs() < 1.0);
    // 道の次の点（1 tick に 1 つまで進める）
    if let (Some(&w), Some(wp)) = (m.ai.path.first(), next_point(&m.ai, wide)) {
        let mut at = (m.pos[0] - wp[0]).abs() < reach && (m.pos[2] - wp[2]).abs() < reach && (m.pos[1] - wp[1]).abs() < 1.0;
        // 歩き回りの最後の点は、手前 0.6（横のまっすぐの距離）で着いたと見て歩くのをやめる。見るのは 2 tick に 1 回で、やめるのは次の tick なので、
        // 0.57 で見ると止まる所が合う（BDS 1.26.70.3 12/26 bp/KaroWy1: 長さ 3 の箱のスケルトン・ゾンビ・村人・牛は、床では真ん中の 0.43〜0.56 手前で
        // 力を抜いて滑り、苗の茂みでは 0.56〜0.58 手前で止まった。前は 0.45 まで寄り、溝の底では仲間を外の見える列まで押していた）。
        // 幅が 1 マスより広いモブ・歩き回りでない行き先（仕事場・追いかける相手など）は測っていないので前のまま
        if !at && wide == 1 && basic_move(d) && m.ai.path.len() == 1 && m.ai.target.is_none() && m.ai.stroll_goal == Some(goal) && (m.age + m.rid) % 2 == 0 {
            at = hdist2(m.pos, wp) < 0.57 * 0.57 && (m.pos[1] - wp[1]).abs() < 1.0;
        }
        let nocut = m.ai.path_nocut.len() == m.ai.path.len() && m.ai.path_nocut[0];
        let cut = !nocut && m.ai.path.len() >= 2 && target_next_in_direction(m.pos, w, m.ai.path[1], wide);
        if at || cut {
            m.ai.path.remove(0);
            if m.ai.path_nocut.len() == m.ai.path.len() + 1 {
                m.ai.path_nocut.remove(0);
            }
            if m.ai.path_floor.len() == m.ai.path.len() + 1 {
                m.ai.path_floor.remove(0);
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
    // 相手まで道が続いていない（壁・柵・火の向こう）: 近づける所まで来たら、押し続けずに待つ（BDS 1.26.70.3 12/24 bp/KaroStp7: 壁ごしの
    // ゾンビ・クリーパー・スケルトン・ヴィンディケーターは道の終わりで止まり、200 tick で 1 度も跳ばない）。クモは壁を登るので、まっすぐ。
    // 道を探す番（path_budget）が 40 tick 回って来なければ、前と同じにまっすぐ
    if m.ai.path.is_empty() && (m.ai.target.is_some() || m.ai.x.prey.is_some()) && m.ai.routed == Some(goal) && !d.flies && d.brain != Brain::Spider && !super::slime::is_slime(m) && m.age <= m.ai.path_at + 40 {
        m.ai.stuck_at = m.age;
        m.ai.stuck_pos = m.pos;
        return;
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
    let next = next_point(&m.ai, wide).unwrap_or(goal);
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
    // 向きを回す → 向いた方へ進む
    let s = d.speed * mult * super::more::zombie_baby_speed(m) * (m.effects.movement() / 0.1);
    let turn = if basic_move(d) { run_up_turn(&m.ai, m.age, s, max_turn(d)) } else { max_turn(d) };
    m.yaw = rotlerp(m.yaw, (-dx.atan2(dz)).to_degrees(), turn);
    let (fx, fz) = (-m.yaw.to_radians().sin(), m.yaw.to_radians().cos());
    let left = (m.ai.path.len() <= 1).then_some(l);
    let s = if basic_move(d) { stride(&mut m.ai, m.age, s, left) } else { s };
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
    if water && next[1] > m.pos[1] + 0.1 && path::fords(d) && path::in_ford(c.t, c.sh, path::node_of(m.pos, 1)) {
        // ゾンビの仲間: 深さ 2 までの水では、岸の高さへ上がる（もっと深い所では沈んで底を歩く）
        m.vel[1] += 0.04;
    } else if water && floats(d) && c.t.is_water(c.sh, [m.pos[0].floor() as i32, (m.pos[1] + 0.6).floor() as i32, m.pos[2].floor() as i32]) {
        m.vel[1] = m.vel[1].max(0.04);
    }
    // 次の点が高く、すぐ近くなら跳ぶ（Java: 高さの差 > 段差 0.6・横の距離² < max(1, 幅)）。階段の低い側からは、跳ばずに歩いて上がる
    let dy = next[1] - m.pos[1];
    // 跳んでも届かない高さ（1.25）の点: 落ちる前に探した道が残っている。跳ばずに、今の場所から探し直す（10 tick に 1 回まで）。
    // BDS 1.26.70.3（12/26 bp/KaroTrS3）: 2 マスの溝へ落ちたスケルトンは底でほとんど跳ばない（宙にいたのは 3%）。前は落ちる前の道の
    // 2 マス上の点を追って底で跳び続けた（27〜40%。溝から外を撃つ数も 6 対 34）
    if dy > 1.3 && m.on_ground && !water && !climber && !m.ai.path.is_empty() && !d.flies && !super::slime::is_slime(m) && !super::bp_parts::in_climbable(c.t, c.sh, m.pos) {
        if m.age >= m.ai.path_at + 10 {
            m.ai.path.clear();
            m.ai.path_nocut.clear();
            m.ai.path_floor.clear();
            m.ai.path_goal = None;
        }
        return;
    }
    if dy > 0.6 && dx * dx + dz * dz < d.width.max(1.0) && m.on_ground && m.ai.jump_cd == 0 && !m.ai.path.first().is_some_and(|&p| path::by_stairs(c.t, c.sh, p, dx, dz)) {
        m.vel[1] = 0.42;
        m.ai.jump_cd = 10;
    }
    // くぼみのあるブロック（堆肥箱・大釜・ホッパー）の中にいる: 縁を跳び越えて出る。次の点が同じ高さなので上の条件では跳ばず、中で押し続けたままだった。
    // BDS 1.26.70.3 の実測（12/23 Karo1545dA）: 堆肥箱・大釜の中に置いた村人 6 人は 0〜18 秒で自分で出た。KDS は 60 秒で 1 人も出なかった（#1545 資源1 の農民）
    if d.custom.is_none() && m.on_ground && m.ai.jump_cd == 0 && m.vel[1] <= 0.0 {
        let foot = [m.pos[0].floor() as i32, (m.pos[1] + 0.01).floor() as i32, m.pos[2].floor() as i32];
        let other = next[0].floor() as i32 != foot[0] || next[2].floor() as i32 != foot[2];
        // 体の真ん中が箱の中なら、くぼみではなくブロックに埋まっている: 跳ばない（12/23 #1610: ピストンでガラスに埋めた牛・村人が
        // 跳んでガラスの上へ出ていた。BDS は埋まったまま）
        let (lx, ly, lz) = (m.pos[0] - foot[0] as f32, m.pos[1] - foot[1] as f32, m.pos[2] - foot[2] as f32);
        // 縁は、進む先（0.3 先）の体に当たる箱だけ（横にある開いたトラップドア・扉の板では跳ばない）
        let (ax, az, hw) = (lx + dx / l * 0.3, lz + dz / l * 0.3, bw / 2.0 - 1e-3);
        let rim = c.t.boxes(c.sh, foot).iter().filter(|b| ax + hw > b[0] && ax - hw < b[3] && az + hw > b[2] && az - hw < b[5]).map(|b| b[4]).fold(0.0f32, f32::max) - ly;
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

/// 水の中で毎 tick 足す上向きの速さ（くじで掻くほかのモブと違い、いつも同じ速さで浮くもの）。deep(y) は足から y 上が水の中か。
/// BDS 1.26.70.3（12/24 bp/KaroAs2。6 の深さから 10 tick ごとの高さ）: 馬・ロバ・ラバは 1 tick に 0.082 ずつ上がり、水面では −0.44〜−0.9 の間を
/// 約 20 tick で上下する。ストライダーは 0.05 ずつ上がって −0.6 で止まる（前は底へ沈んだ）。ハチ・アレイは 0.045 ずつ、オウムは 0.1 から速くなって
/// 水の外へ飛び出す
pub(super) fn lift(m: &Mob, mut deep: impl FnMut(f32) -> bool) -> Option<f32> {
    Some(match m.def().id.as_str() {
        // ゾンビホースも同じ動き。人を乗せても変わらない。スケルトンホースは乗せても乗せなくても沈む（BDS 1.26.70.3・12/25 par/bp/KaroMsA）
        "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" | "minecraft:zombie_horse" => {
            if deep(0.72) || m.vel[1] > 0.0 && deep(0.6) { 0.0364 } else { 0.0 }
        }
        "minecraft:strider" => {
            if deep(0.7) { 0.03 } else if deep(0.6) { 0.022 } else if deep(0.5) { 0.018 } else { 0.0 }
        }
        "minecraft:bee" | "minecraft:allay" if deep(0.1) => 0.029,
        "minecraft:parrot" if deep(0.1) => 0.046,
        "minecraft:bee" | "minecraft:allay" | "minecraft:parrot" => 0.02,
        _ => return None,
    })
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

/// 陸で跳ねる（着いた次の tick に）。残っている速さに足す。向きは毎回くじ（数は look.rs の Flop。BDS 1.26.70.3 12/24 bp/KaroSn1）
pub(super) fn flop(m: &mut Mob, c: &mut Ctx, up: f32, side: f32) {
    let r = &mut *c.rng;
    m.vel = [m.vel[0] + (r.f32() * 2.0 - 1.0) * side, m.vel[1] + up, m.vel[2] + (r.f32() * 2.0 - 1.0) * side];
    m.yaw = r.f32() * 360.0;
    m.on_ground = false;
}

/// ドラウンドが泳ぐ: 行き先へ速さを向け直す（水の中の物理は mod.rs。水の生き物は swim.rs）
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

#[cfg(test)]
mod stride_tests {
    use super::*;

    /// 石の上のゾンビ（速さ 0.23）の 1 tick の動き
    fn walk(ai: &mut crate::game::mobs::Ai, from: u64, n: u64) -> Vec<f32> {
        let mut v = 0.0f32;
        (from..from + n)
            .map(|age| {
                let s = stride(ai, age, 0.23, None);
                v = v * 0.546 + 0.98 * s * s;
                v
            })
            .collect()
    }

    /// BDS 1.26.70.3（12/24 bp/KaroWk1）: 全速は 0.1142。10 tick かけて上がる
    #[test]
    fn ten_ticks_to_full_speed() {
        let mut ai = crate::game::mobs::Ai::default();
        let v = walk(&mut ai, 100, 30);
        assert!((v[29] - 0.1142).abs() < 1e-3, "{v:?}");
        assert!(v[0] < 0.001 && v[4] < 0.03 && v[8] > 0.07 && v[8] < 0.1, "{v:?}");
        assert!((ai.pace - 0.23).abs() < 1e-6);
    }

    /// 続けて歩いている間は保つ・1 tick でも空けば 0 から・相手がいれば 40 tick までは保つ・遅くなる効果はすぐ
    #[test]
    fn restarts_after_a_stop() {
        let mut ai = crate::game::mobs::Ai::default();
        walk(&mut ai, 0, 20);
        assert_eq!(stride(&mut ai, 20, 0.1, None), 0.1);
        assert!(stride(&mut ai, 22, 0.23, None) < 0.03);
        ai.target = Some(1);
        walk(&mut ai, 23, 20);
        assert_eq!(stride(&mut ai, 82, 0.23, None), 0.23);
        assert!(stride(&mut ai, 123, 0.23, None) < 0.03);
    }

    /// 歩き始めから n tick の体の向き（0 度から to 度へ）
    fn turn(ai: &mut crate::game::mobs::Ai, from: u64, to: f32, n: u64) -> Vec<f32> {
        let mut yaw = 0.0f32;
        (from..from + n)
            .map(|age| {
                yaw = rotlerp(yaw, to, run_up_turn(ai, age, 0.23, 30.0));
                stride(ai, age, 0.23, None);
                yaw
            })
            .collect()
    }

    /// BDS 1.26.70.3: 歩き始めは 30 → 90 → 135・180 度近くは 30・60・60・残り。全速の途中は 30 度ずつ
    #[test]
    fn turns_faster_while_starting() {
        let mut ai = crate::game::mobs::Ai::default();
        assert_eq!(turn(&mut ai, 100, 135.0, 4), [30.0, 90.0, 135.0, 135.0]);
        assert_eq!(turn(&mut ai, 200, -170.0, 5), [-30.0, -90.0, -150.0, -170.0, -170.0]);
        walk(&mut ai, 300, 20);
        assert_eq!(turn(&mut ai, 320, 135.0, 5), [30.0, 60.0, 90.0, 120.0, 135.0]);
        // 相手がいて少し止まっただけなら助走は続き（stride と同じ）、30 度ずつ
        ai.target = Some(1);
        assert_eq!(turn(&mut ai, 340, 135.0, 5), [30.0, 60.0, 90.0, 120.0, 135.0]);
        // 既定でない max_turn はそのまま
        assert_eq!(run_up_turn(&crate::game::mobs::Ai { pace: 0.02, pace_at: 9, ..Default::default() }, 10, 0.23, 10.0), 10.0);
    }

    /// 歩き始めた体を、まだ回っていない頭の方へ引き戻さない。頭は 10 度ずつ
    #[test]
    fn body_keeps_the_way_it_walks() {
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut ms = crate::game::mobs::Mobs::default();
        let rid = ms.spawn(&sh, crate::game::mobs::tables().find("minecraft:zombie").unwrap(), [0.5, 200.0, 0.5], 0.0, true);
        let mut m = ms.list.remove(&rid).unwrap();
        (m.age, m.vel, m.head_yaw, m.yaw) = (100, [0.0; 3], 0.0, 0.0);
        (m.ai.look_at, m.ai.goal, m.ai.path, m.ai.stuck_at) = (None, Some(([-20.5, 200.0, -20.5], 1.0)), vec![[-21, 200, -21]], 100);
        let (mut t, mut rng) = (crate::game::mobs::physics::Terrain::default(), Rng::seeded(7));
        let mut got = vec![];
        for _ in 0..5 {
            m.age += 1;
            face(&mut m);
            m.on_ground = true;
            let (mut budget, mut actions) = (4, vec![]);
            let mut c = Ctx { sh: &sh, t: &mut t, players: &[], tick: m.age, rng: &mut rng, sky: 15, difficulty: 2, path_budget: &mut budget, actions: &mut actions };
            steer(&mut m, &mut c, false);
            got.push((m.yaw.round(), m.head_yaw.round()));
        }
        assert_eq!(got, [(30.0, 0.0), (90.0, 10.0), (135.0, 20.0), (135.0, 30.0), (135.0, 40.0)]);
    }

    /// 最後の点の手前だけ、距離の 2 乗（0.5〜1）で遅くなる
    #[test]
    fn slows_before_the_last_point() {
        let mut ai = crate::game::mobs::Ai::default();
        walk(&mut ai, 0, 20);
        for (age, left, want) in [(20, 3.0, 0.23), (21, 1.0, 0.23), (22, 0.9, 0.23 * 0.81), (23, 0.5, 0.115)] {
            assert!((stride(&mut ai, age, 0.23, Some(left)) - want).abs() < 1e-5, "{left}");
        }
    }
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

    /// 出来事で型が決まる（番号はその型になるまで進める: mod.rs の spawn_ex）
    #[test]
    fn events_pick_the_kind() {
        for (id, ev, want) in [
            ("minecraft:drowned", "minecraft:as_ranged_adult", Some(true)),
            ("minecraft:drowned", "minecraft:as_adult", Some(false)),
            ("minecraft:drowned", "minecraft:entity_spawned", None),
            ("minecraft:frostbite", "minecraft:as_ranged_baby", Some(true)),
            ("minecraft:piglin", "spawn_adult_ranged", Some(true)),
            ("minecraft:piglin", "spawn_adult_ranged_no_hunting", Some(true)),
            ("minecraft:piglin", "spawn_adult_melee", Some(false)),
            ("minecraft:piglin", "spawn_adult", None),
            ("minecraft:zombie", "minecraft:as_ranged_adult", None),
        ] {
            assert_eq!(wants_throw(id, Some(ev)), want, "{id} {ev}");
        }
        assert_eq!(wants_throw("minecraft:piglin", None), None);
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
