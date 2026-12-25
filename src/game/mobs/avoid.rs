//! 嫌いなブロックから離れる（行動パックの minecraft:behavior.avoid_block。hoglin.json・piglin.json）と、嫌いなモブ・人から離れる
//! （minecraft:behavior.avoid_mob_type。後ろの scan。バニラのモブは全部ここ、行動パックの独自モブは custom_ai.rs）。
//!
//! ブロックのほう:
//! - ホグリン: 歪んだキノコ・ネザーポータル・リスポーンアンカー。人を襲うより先（priority 1）。離れきると 10〜15 秒は人を狙わない
//!   （on_escape → attack_cooldown）
//! - ピグリン: 魂の火・魂のランタン・魂の松明・魂の焚き火。走る速さ 1.1 倍。人を狙っている間は離れない（priority 9 は殴る・撃つより後）。
//!   離れ始めたら、人を見つけても離れきるまで走る
//! - 5 tick ごとに、横 8・縦 4 の中のいちばん近い物を探す。声（retreat）は 2〜5 秒おき
//!
//! BDS 1.26.70.3 12/24（bp/KaroAv1。物のまわり 3 マスに 6 体、10 tick ごとの距離）: ホグリンは 3 → 60 tick 後に 10.6・80 tick 後に 12.3、
//! ピグリンは 60 tick 後に 9〜12 まで離れてそのまま。物のそばに人がいても、ホグリンは 9 より近くへ来なかった。
//! ピグリンは歪んだキノコを、ゾグリンはどれも避けない。前の KDS はどれにも近寄って、まわりを歩いていた

use super::ai::{self, Ctx};
use super::newmob::Special;
use super::wither::Tgt;
use super::*;
use std::collections::HashSet;
use std::sync::OnceLock;

const RANGE: i32 = 8;
const HEIGHT: i32 = 4;

/// 避けるブロックの番号（ホグリン・ピグリン）
fn wanted(sh: &Shared) -> &'static [HashSet<u32>; 2] {
    static W: OnceLock<[HashSet<u32>; 2]> = OnceLock::new();
    W.get_or_init(|| {
        let of = |l: &[&str]| sh.blocks.states.iter().filter(|b| l.contains(&b.name.trim_start_matches("minecraft:"))).map(|b| b.network_hash).collect();
        [of(&["warped_fungus", "portal", "respawn_anchor"]), of(&["soul_fire", "soul_lantern", "soul_torch", "soul_campfire"])]
    })
}

/// 避けるブロックが近くにあれば、離れる相手（flee_from）を入れる。離れるのは ai::think の「逃げる」。think の頭から
pub(super) fn think(m: &mut Mob, c: &mut Ctx) {
    let hog = match m.def().id.as_str() {
        "minecraft:hoglin" => true,
        "minecraft:piglin" => false,
        _ => return,
    };
    // モブから離れるほうが先（ホグリン 0 < 1・ピグリン 4 < 9）
    if m.ai.x.scared != 0 {
        return;
    }
    let x = &mut m.ai.x;
    // 離れている途中: 行き先に着くまで走る
    let running = x.avoiding && x.flee_from.is_some() && x.flee_until > m.age;
    if running && m.ai.goal.is_some() {
        x.flee_until = m.age + 10;
    }
    if (m.age + m.rid) % 5 != 0 || running && m.ai.goal.is_some() || !hog && m.ai.target.is_some() && !running {
        return;
    }
    let near = c.sh.world().and_then(|w| {
        let p = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
        w.nearest_block(p, RANGE, HEIGHT, &wanted(c.sh)[!hog as usize], &c.sh.blocks, c.sh.fallback_block, |_| true)
    });
    let Some(b) = near else {
        if std::mem::take(&mut m.ai.x.avoiding) {
            m.ai.x.flee_from = None;
            m.ai.goal = None;
            m.ai.path.clear();
            if hog {
                m.ai.x.no_hunt = m.age + c.rng.range(200, 300) as u64;
            }
        }
        return;
    };
    let at = [b[0] as f32 + 0.5, b[1] as f32, b[2] as f32 + 0.5];
    m.ai.x.avoiding = true;
    m.ai.x.flee_from = Some(at);
    m.ai.x.flee_until = m.age + 10;
    m.ai.x.flee_speed = if hog || ai::dist2(at, m.pos) >= 49.0 { 1.0 } else { 1.1 };
    if m.ai.x.t2 <= m.age {
        m.ai.x.t2 = m.age + c.rng.range(40, 100) as u64;
        c.actions.push(Action::Sound { mob: m.rid, name: "retreat" });
    }
}

/// 嫌われる側の印（行動パックの avoid_mob_type が見る type_family ごと）
const WOLF: u16 = 1;
const CREAKING: u16 = 1 << 1;
const PIGMAN: u16 = 1 << 2;
const ZOGLIN: u16 = 1 << 3;
/// ゾンビ・ゾンビ村人・襲撃者・ヴェックス
const RAIDER: u16 = 1 << 4;
const AXOLOTL: u16 = 1 << 5;
const PIGLIN: u16 = 1 << 6;
const HOGLIN: u16 = 1 << 7;
/// ネコ・ヤマネコ
const FELINE: u16 = 1 << 8;
/// ガーディアン・エルダーガーディアン
const GUARDIAN: u16 = 1 << 9;
const LLAMA: u16 = 1 << 10;
const BEAR: u16 = 1 << 11;
const MONSTER: u16 = 1 << 12;
/// 人（サバイバルとアドベンチャー）
const PLAYER: u16 = 1 << 13;
/// 人と、パンダのほかのモブ全部
const OTHERS: u16 = 1 << 14;

/// 嫌いな相手と、離れる速さの倍率（相手が 7 より遠い時・近い時）
#[derive(Clone, Copy)]
struct Fear {
    who: u16,
    walk: f32,
    sprint: f32,
    /// だれかを狙っている相手が、自分の側より多い時だけ（check_if_outnumbered）。自分の側の印と、数える広さ
    crowd: Option<(u16, f32)>,
}

const fn fear(who: u16, walk: f32, sprint: f32) -> Fear {
    Fear { who, walk, sprint, crowd: None }
}

const fn mob_fear(who: u16, own: u16, dist: f32) -> Fear {
    Fear { who, walk: 1.0, sprint: 1.2, crowd: Some((own, dist)) }
}

/// 行動パックの avoid_mob_type の数。クモのアルマジロ嫌いは、BDS 1.26.70.3 でも離れなかった（12/24 bp/KaroAm1）ので入れない。
/// 魚は、近くても 1.5 倍のまま（行動パックは近いと 2 倍。BDS で離れた速さ〔10 tick にタラ 0.7・熱帯魚 0.9・サケ 1.0・フグ 1.3〕は、
/// 1.5 倍で泳ぐ速さ〔swim.rs の式で 0.74・1.06・1.06・1.24〕に合う）。
/// entity_types ごとの max_dist（ウサギの 4 など）は、離れ始める広さには効かない（scan の測り）ので、数を比べる広さにだけ使う
fn fears(id: &str) -> &'static [Fear] {
    match id.strip_prefix("minecraft:").unwrap_or("") {
        "skeleton" | "stray" | "bogged" | "parched" => const { &[fear(WOLF, 1.2, 1.2)] },
        "creeper" => const { &[fear(FELINE, 1.0, 1.2)] },
        "phantom" => const { &[fear(FELINE, 1.0, 1.0)] },
        "pillager" | "vindicator" => const { &[fear(CREAKING, 1.0, 1.2)] },
        "evocation_illager" => const { &[fear(PLAYER, 0.6, 1.0), fear(CREAKING, 1.0, 1.2)] },
        "piglin" => const { &[fear(PIGMAN | ZOGLIN, 1.0, 1.0), mob_fear(HOGLIN, PIGLIN, 16.0)] },
        "hoglin" => const { &[mob_fear(PIGLIN, HOGLIN, 10.0)] },
        "villager" => const { &[fear(RAIDER, 0.6, 0.6)] },
        "villager_v2" => const { &[fear(RAIDER | ZOGLIN, 0.6, 0.6)] },
        "wandering_trader" => const { &[fear(RAIDER | PIGMAN | ZOGLIN, 0.6, 0.6)] },
        "cat" | "ocelot" => const { &[fear(PLAYER, 0.8, 1.33)] },
        "fox" => const { &[fear(PLAYER | WOLF | BEAR, 1.0, 1.5)] },
        "rabbit" => const { &[fear(PLAYER | WOLF, 1.5, 1.8), fear(MONSTER, 1.5, 1.5)] },
        "panda" => const { &[fear(OTHERS, 1.0, 1.5)] },
        "wolf" => const { &[fear(LLAMA, 1.5, 1.5)] },
        "dolphin" => const { &[fear(GUARDIAN, 1.0, 1.0)] },
        "cod" | "tropicalfish" | "pufferfish" | "salmon" => const { &[fear(PLAYER | AXOLOTL, 1.5, 1.5)] },
        _ => &[],
    }
}

/// 嫌われる側としての印（種類から分かる分）
fn threat(d: &MobDef) -> u16 {
    let mut b = 0;
    for f in &d.families {
        b |= match f.as_str() {
            "wolf" => WOLF,
            "creaking" => CREAKING,
            "zombie_pigman" => PIGMAN,
            "zoglin" => ZOGLIN,
            "zombie" | "zombie_villager" | "illager" | "vex" => RAIDER,
            "axolotl" => AXOLOTL,
            "piglin" => PIGLIN,
            "hoglin" => HOGLIN,
            "cat" | "ocelot" => FELINE,
            "guardian" | "guardian_elder" => GUARDIAN,
            "llama" => LLAMA,
            "polarbear" => BEAR,
            "monster" => MONSTER,
            _ => 0,
        };
    }
    if d.id != "minecraft:panda" && !matches!(d.brain, Brain::Vehicle | Brain::Stand | Brain::Hang) {
        b |= OTHERS;
    }
    b
}

/// 種類ごとの決まり
struct Kind {
    bits: u16,
    fears: &'static [Fear],
    /// 気づく広さ（avoid_mob_type の根の max_dist。書いていないモブは 3）
    wide: f32,
    /// 見えない相手からも離れる（ignore_visibility）
    blind: bool,
    /// 気づく見込みを、相手の強さ 1 あたり 0.14 にする（probability_per_strength）
    unsure: bool,
}

fn kind(d: &MobDef) -> Kind {
    let id = d.id.strip_prefix("minecraft:").unwrap_or("");
    let wide = match id {
        "wandering_trader" => 6.0,
        "phantom" | "panda" => 16.0,
        _ => 3.0,
    };
    Kind { bits: threat(d), fears: fears(&d.id), wide, blind: id == "phantom", unsure: matches!(id, "wolf" | "dolphin") }
}

/// 自分の体の箱を、上下と横に r ずつ広げた箱に、相手の体の箱が触れるか（at = 足元、size = 幅と高さ）
pub(super) fn touches(at: [f32; 3], size: (f32, f32), r: f32, to: [f32; 3], other: (f32, f32)) -> bool {
    let w = r + (size.0 + other.0) / 2.0;
    (to[0] - at[0]).abs() < w && (to[2] - at[2]).abs() < w && to[1] < at[1] + size.1 + r && to[1] + other.1 > at[1] - r
}

/// 嫌われる側 1 つ
struct Foe<'a> {
    bits: u16,
    pos: [f32; 3],
    eye: [f32; 3],
    size: (f32, f32),
    who: Tgt,
    /// モブ = だれかを狙っている、人 = しゃがんでいる
    on: bool,
    strength: u8,
    /// 人: 信頼しているキツネが見分ける番号（tame::owner_key）と、手の物
    key: i64,
    held: &'a str,
}

/// 離れている間に、狙っている相手を忘れる（remove_target）。ときどき retreat の声も出す（avoid_mob_sound）
pub(super) fn retreats(d: &MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:hoglin" | "minecraft:piglin")
}

/// 離れるより、撃つほうが先（行動パックの優先: ranged_attack 0・avoid_mob_type 4）
fn shoots_first(d: &MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:skeleton" | "minecraft:stray" | "minecraft:bogged" | "minecraft:parched")
}

/// いまの姿が avoid_mob_type を持つか（飼われたネコ・オオカミ、信頼したヤマネコ、心配性でないパンダは持たない）
fn shy(x: &Mob) -> bool {
    match x.def().special {
        Special::Wolf | Special::Cat => !x.tamed,
        Special::Ocelot => !x.tamed && !x.ai.x.flag,
        Special::Panda => x.variant == 2,
        _ => true,
    }
}

/// 離れるより先のことをしている（行動パックの優先の順。誘いの食べ物と取引は scan で見る）
fn busy(x: &Mob) -> bool {
    let (d, a) = (x.def(), &x.ai);
    a.panic_until > x.age
        || x.mount.is_some()
        || x.rider.is_some()
        || x.leash.is_some()
        || x.knot.is_some()
        // 恋は、ホグリンと村人だけ離れるほうが先
        || a.mate.is_some() && x.vl.is_none() && d.id != "minecraft:hoglin"
        || a.x.admire != 0
        || a.x.cast.is_some()
        || x.vl.as_ref().is_some_and(|v| v.sleeping)
        || d.brain == Brain::Exploder && a.fuse >= 0
        || shoots_first(d) && (a.target.is_some() || a.foe.is_some())
        || match d.special {
            Special::Cat | Special::Ocelot => a.x.prey.is_some(),
            // 信頼している人を守っている間は離れない（fox.json の defend_trusted_target 0・avoid_mob_type 5）
            Special::Fox => a.target.is_some(),
            Special::Panda => a.target.is_some() || super::critters::fixed(x),
            _ => false,
        }
}

/// 離れるより先にすることが、いまできたか（走っている間も毎 tick。ai::think から）
pub(super) fn yields(m: &mut Mob, c: &mut Ctx) -> bool {
    let d = m.def();
    if m.ai.panic_until > m.age {
        return true;
    }
    if shoots_first(d) {
        return (c.tick + m.rid) % 10 == 0 && ai::find_player(m, c, ai::reach(m), d.must_see).is_some();
    }
    if d.brain == Brain::Exploder {
        // 導火線（creeper.json の swell は priority 2・avoid_mob_type は 3）: 火のつく近さに見える人がいれば、そちらが先
        if let Some(id) = ai::in_swell(m, c) {
            m.ai.target = Some(id);
            return true;
        }
        return m.ai.fuse >= 0;
    }
    d.id == super::evoker::ID && super::evoker::casts(m, c)
}

/// 嫌いなモブ・人が近くに見えたら離れ始める（2 tick ごと。tame::tick から）。走り始めたら、行き先に着くまで走る（ai::flee）。
///
/// 離れる距離は、行き先がくじ引きなので 1 回ずつ違う（12/25 bp/KaroAway1。3.2 先のゾンビから村人を 32 回ずつ: BDS は 4.8〜22 で平均 14.0、
/// KDS は 6.4〜22 で平均 13.8）。1〜2 回だけ見て、短い・長いと決めない
///
/// BDS 1.26.70.3 で測った（12/24 bp/KaroAv2・KaroAv3。11 組を、横・ななめ・高さを変えて並べ、10 tick ごとの距離を見た）:
/// - 気づくのは、自分の体の箱を上下と横に max_dist（avoid_mob_type の根。書いていなければ 3）ずつ広げた箱に、相手の体が触れた時。
///   横は、クリーパーとネコ・ピグリンとゾンビピグリン・ウサギとゾンビ・略奪者とクリーキングが 3.3 で離れ 3.8 で離れない。ななめは 3.3 ずつ
///   （まっすぐ 4.7）でも離れる。体の大きいシロクマからは、キツネが 3.8 でも離れて 4.6 では離れない。max_dist 6 の行商人は 6.0 でも離れる。
///   高さは、相手が 4 段上・4 段下までは離れて、5 段は離れない（ピグリン・村人）
/// - 見えている相手からだけ（ガラス・石・柵の裏からは離れない）。ネコとヤマネコは昼も夜も、サバイバルの人が 3.3 まで来ると必ず離れた。
///   クリエイティブの人からは離れない
/// - 行き先は、相手と反対の側の横 16・高さ 7 の中から（ai::flee）。離れた先は 5〜20。着いてもまだ近ければ、また選ぶ
/// - 速さ（bp/KaroAm1。3.2 先に相手を置いた 10 tick ごとの距離）: ピグリンはゾンビピグリンから 3.4・5.1・7.3・8.7・9.2。略奪者はクリーキングから
///   6.4・8.3・9.5・10.7・11.8。エヴォーカーは 4.5・9.4・10.1。村人は 4.6・5.8・6.8・7.7・8.7・9.4・9.6。魚は人からタラ 8.7・熱帯魚 8.6・フグ 12・
///   サケ 13。ホグリンは、人を狙っているピグリン 2 体に 1 体で会うと離れる
///
/// 前の KDS は、種類ごとに 5 か所へ分かれていて、人から 10・ネコから 6・敵から 4 など、まっすぐの距離で気づいていた（ネコは 10 より近い人から
/// いつまでも離れ続け、クリエイティブの人からも離れた。オオカミは 24 先のラマから離れた）
pub(super) fn scan(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>) {
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    if m.tick % 2 != 1 {
        return;
    }
    let kinds = KINDS.get_or_init(|| tables().defs.iter().map(kind).collect());
    let (mut foes, mut timid) = (Vec::<Foe>::new(), Vec::<u64>::new());
    // (次元, x, foes の番号)
    let mut order: Vec<(i32, f32, usize)> = vec![];
    // 嫌われる側は、前の回にいた嫌う側が見る印の物だけ集める。足りなければもう 1 回
    loop {
        foes.clear();
        timid.clear();
        order.clear();
        let mut need = 0;
        for x in m.list.values().filter(|x| x.dead.is_none() && x.health > 0.0) {
            let Some(k) = kinds.get(x.def) else { continue };
            if k.bits & m.dread != 0 {
                order.push((x.dim, x.pos[0], foes.len()));
                foes.push(Foe { bits: k.bits, pos: x.pos, eye: x.eye(), size: x.size(), who: Tgt::M(x.rid), on: x.ai.target.is_some() || x.ai.foe.is_some(), strength: x.strength, key: 0, held: "" });
            }
            // 動いていない（人から遠い）モブは見ない
            if !k.fears.is_empty() && (shy(x) || x.ai.x.scared != 0) && m.ticks_chunk(shared, x.dim, x.chunk()) {
                timid.push(x.rid);
                need |= k.fears.iter().fold(0, |b, f| b | f.who | f.crowd.map_or(0, |c| c.0));
            }
        }
        let short = need & !m.dread != 0;
        m.dread = need;
        if !short {
            break;
        }
    }
    if timid.is_empty() {
        return;
    }
    for (&id, s) in sessions.iter().filter(|(_, s)| super::critters::live(s)) {
        order.push((s.dim, s.position[0], foes.len()));
        foes.push(Foe {
            bits: PLAYER | OTHERS,
            pos: super::critters::sfeet(s),
            eye: crate::game::survival::eye_pos(s, shared),
            size: (0.6, s.body.height()),
            who: Tgt::P(id),
            on: s.body.sneaking,
            strength: 0,
            key: super::tame::owner_key(s),
            held: super::critters::held(shared, s),
        });
    }
    order.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let widest = foes.iter().map(|f| f.size.0).fold(0.0, f32::max);
    // 横（x）が at から r までの者
    let within = |dim: i32, at: f32, r: f32| {
        let from = order.partition_point(|o| (o.0, o.1) < (dim, at - r));
        order[from..].iter().take_while(move |o| o.0 == dim && o.1 <= at + r).map(|o| &foes[o.2])
    };
    let mut rng = Rng::seeded(m.tick.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    for rid in timid {
        let x = &m.list[&rid];
        let (k, d, me) = (&kinds[x.def], x.def(), &x.ai.x);
        let (pos, dim, age, eye, size, was) = (x.pos, x.dim, x.age, x.eye(), x.size(), me.scared);
        // 誘いの食べ物を持った人がいる間は、付いて行くほうが先（tempt はネコ 5・キツネ 4・ウサギ 3・パンダ 4 で、どれも avoid_mob_type より先）
        let lured = |x: &Mob| {
            x.ai.tempted.is_some()
                || matches!(d.special, Special::Cat | Special::Ocelot | Special::Fox | Special::Rabbit | Special::Panda)
                    && d.tempt.as_ref().is_some_and(|(items, _)| within(dim, eye[0], 10.0).any(|p| ai::dist2(p.eye, eye) < 100.0 && items.iter().any(|i| *i == p.held)))
        };
        let traded = |x: &Mob| x.trade.is_some() && sessions.values().any(|s| s.trading.as_ref().is_some_and(|t| t.villager == rid));
        let free = |x: &Mob| shy(x) && !busy(x) && !lured(x) && !traded(x);
        // 走っている途中: 相手がいまいる所までの近さで速さを決める
        if was == 2 && me.flee_until > age && age < me.scared_at + 200 && x.ai.goal.is_some_and(|g| ai::dist2(g.0, pos) > 1.0) && free(x) {
            let at = match me.scared_by {
                Some(Tgt::M(r)) => m.list.get(&r).map(|t| t.pos),
                Some(Tgt::P(id)) => sessions.get(&id).map(super::critters::sfeet),
                None => None,
            };
            let pace = me.scared_run[at.is_some_and(|p| ai::dist2(p, pos) < 49.0) as usize];
            let me = &mut m.list.get_mut(&rid).unwrap().ai.x;
            me.flee_until = age + 10;
            me.flee_speed = pace;
            continue;
        }
        let mut near: Vec<(f32, &Foe, &Fear)> = vec![];
        if was != 0 || age >= me.scared_at {
            for f in within(dim, pos[0], k.wide + (size.0 + widest) / 2.0) {
                if f.who == Tgt::M(rid) || !touches(pos, size, k.wide, f.pos, f.size) {
                    continue;
                }
                // キツネは、信頼している人と、しゃがんでいる人からは離れない
                if d.special == Special::Fox && f.bits & PLAYER != 0 && (f.on || me.trust.contains(&f.key)) {
                    continue;
                }
                let want = k.fears.iter().find(|q| {
                    q.who & f.bits != 0
                        && q.crowd.is_none_or(|(own, r)| {
                            let count = |bits: u16, on: bool| within(dim, pos[0], r).filter(|t| t.who != Tgt::M(rid) && t.bits & bits != 0 && (t.on || !on) && ai::dist2(t.pos, pos) < r * r).count();
                            f.on && count(q.who, true) > count(own, false) + 1
                        })
                });
                if let Some(q) = want {
                    near.push((ai::dist2(f.pos, pos), f, q));
                }
            }
        }
        let calm = near.is_empty();
        let go = !calm && free(x);
        if !go && was == 0 {
            continue;
        }
        // いちばん近い、見えている相手から
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let found = near.iter().filter(|_| go).take(4).find(|n| {
            // 気づく見込み（オオカミとラマ・イルカとガーディアン）。2 tick 分
            let miss = if k.unsure { 1.0 - 0.14 * n.1.strength.max(1) as f32 } else { 0.0 };
            if rng.f32() < miss * miss {
                return false;
            }
            let _dim = crate::game::dim::enter(dim);
            k.blind || super::more::clear_line(m.terrain_in(dim), shared, eye, n.1.eye)
        });
        let Some(x) = m.list.get_mut(&rid) else { continue };
        if let Some(&(d2, f, q)) = found {
            if was == 0 {
                super::critters::spooked(x);
            }
            let me = &mut x.ai.x;
            me.scared = 1;
            me.scared_at = age;
            me.scared_by = Some(f.who);
            me.scared_run = [q.walk, q.sprint];
            me.avoiding = false;
            me.flee_from = Some(f.pos);
            me.flee_until = age + 10;
            me.flee_speed = me.scared_run[(d2 < 49.0) as usize];
        } else if was != 0 {
            x.ai.x.scared = 0;
            x.ai.x.flee_from = None;
            // 離れきった（on_escape_event の become_calm_event）
            if calm && x.def().id == super::piglin::ID {
                super::piglin::calm_down(x);
            }
        } else {
            continue;
        }
        x.ai.goal = None;
        x.ai.path.clear();
        x.ai.path_goal = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fear_of(id: &str) -> Kind {
        kind(&tables().defs[tables().by_id[id]])
    }

    /// a が b を嫌うか
    fn hates(a: &str, b: &str) -> bool {
        let bits = fear_of(b).bits;
        fear_of(a).fears.iter().any(|f| f.who & bits != 0)
    }

    #[test]
    fn who_avoids_whom() {
        for (a, b, yes) in [
            ("creeper", "cat", true),
            ("creeper", "ocelot", true),
            ("creeper", "wolf", false),
            ("phantom", "cat", true),
            ("skeleton", "wolf", true),
            ("wither_skeleton", "wolf", false),
            ("piglin", "zombie_pigman", true),
            ("piglin", "zoglin", true),
            ("piglin", "zombie", false),
            ("villager_v2", "zombie", true),
            ("villager_v2", "drowned", true),
            ("villager_v2", "vindicator", true),
            ("villager_v2", "vex", true),
            ("villager_v2", "zoglin", true),
            ("villager_v2", "zombie_pigman", false),
            ("villager_v2", "witch", false),
            ("wandering_trader", "zombie_pigman", true),
            ("pillager", "creaking", true),
            ("pillager", "warden", false),
            ("fox", "polar_bear", true),
            ("fox", "wolf", true),
            ("fox", "zombie", false),
            ("rabbit", "skeleton", true),
            ("rabbit", "fox", false),
            ("wolf", "trader_llama", true),
            ("dolphin", "elder_guardian", true),
            ("cod", "axolotl", true),
            ("panda", "cow", true),
            ("panda", "panda", false),
            ("panda", "minecart", false),
            ("cow", "wolf", false),
        ] {
            assert_eq!(hates(&format!("minecraft:{a}"), &format!("minecraft:{b}")), yes, "{a} {b}");
        }
    }

    /// 気づく箱（BDS 1.26.70.3 12/24 bp/KaroAv2・KaroAv3 で離れた・離れなかったずれ。ネコは大きさ 0.8・ウサギは 0.6 を掛けた体）
    #[test]
    fn notices_by_boxes() {
        let man = (0.6, 1.9);
        for (name, own, r, other, off, yes) in [
            ("クリーパーとネコ", (0.6, 1.8), 3.0, (0.48, 0.56), [3.3, 0.0, 0.0], true),
            ("クリーパーとネコ", (0.6, 1.8), 3.0, (0.48, 0.56), [3.8, 0.0, 0.0], false),
            ("クリーパーとネコ", (0.6, 1.8), 3.0, (0.48, 0.56), [3.3, 0.0, 3.3], true),
            ("クリーパーとネコ", (0.6, 1.8), 3.0, (0.48, 0.56), [3.8, 0.0, 1.0], false),
            ("ウサギとゾンビ", (0.49, 0.6), 3.0, man, [3.3, 0.0, 3.3], true),
            ("ウサギとゾンビ", (0.49, 0.6), 3.0, man, [3.8, 0.0, 0.0], false),
            ("略奪者とクリーキング", man, 3.0, (0.9, 2.7), [3.3, 0.0, 0.0], true),
            ("略奪者とクリーキング", man, 3.0, (0.9, 2.7), [3.8, 0.0, 0.0], false),
            ("キツネとシロクマ", (0.6, 0.7), 3.0, (1.4, 1.4), [3.8, 0.0, 3.8], true),
            ("キツネとシロクマ", (0.6, 0.7), 3.0, (1.4, 1.4), [4.6, 0.0, 0.0], false),
            ("行商人とゾンビ", man, 6.0, man, [6.0, 0.0, 0.0], true),
            ("ピグリンと 4 段上", man, 3.0, man, [2.1, 4.0, 0.0], true),
            ("ピグリンと 5 段上", man, 3.0, man, [2.1, 5.0, 0.0], false),
            ("ピグリンと 4 段下", man, 3.0, man, [2.1, -4.0, 0.0], true),
            ("ピグリンと 5 段下", man, 3.0, man, [2.1, -5.0, 0.0], false),
        ] {
            let at = [10.5, 64.0, -3.5];
            assert_eq!(touches(at, own, r, [at[0] + off[0], at[1] + off[1], at[2] + off[2]], other), yes, "{name} {off:?}");
        }
    }
}
