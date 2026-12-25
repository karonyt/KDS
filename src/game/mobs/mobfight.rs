//! モブどうしの戦い（BDS の nearest_attackable_target・hurt_by_target の、人でない相手の分）。
//!
//! - 狙った相手のモブを、人と同じ形の写し（PlayerView。id は番号に印を付けたもの）にして ai.rs の考えへ渡す。近づく・殴る・撃つは
//!   人を相手にするときと同じ道を通り、殴る所（mod.rs の do_action）だけがここ（strike）へ来る。
//! - 自分から狙う相手は bp の entities どおり（class_of・hunt_of）。BDS 1.26.70.3 で 1 対 1 の部屋 126 組を見て、狙った組・
//!   狙わなかった組を確かめた（12/22）。ゾンビの仲間・ゴーレム・ゾグリン・飼う動物は前からの所（zhunt・golem・more・tame）。
//! - 仕返し: モブに殴られた・撃たれたら、人に殴られたのと同じ怒り方をする（hurt_by_target のある種類だけ）。
//! - モブどうしの傷は難しさで変えない（BDS: ふつうのゾンビ 3・ウィザースケルトン 9・ヴィンディケーター 13）。
//!
//! 軽さ: 探すのは 10 tick に 1 回（モブごとにずらす）。相手になりうるモブの一覧は、その tick に探す者がいるときだけ 1 回作る。

use super::*;
use std::sync::OnceLock;

/// モブの相手の番号の印（接続の番号と重ならない）
const MARK: u64 = 1 << 63;

pub fn id_of(rid: u64) -> ConnId {
    rid | MARK
}

/// 狙っている相手がモブなら、その番号
pub fn mob_of(id: ConnId) -> Option<u64> {
    (id & MARK != 0).then_some(id & !MARK)
}

// 相手の種類（bp の is_family）
const GOLEM: u32 = 1;
const SNOW: u32 = 2;
const VILLAGER: u32 = 4;
const TRADER: u32 = 16;
const TURTLE: u32 = 32; // 水の外の子ガメ
const PIGLIN: u32 = 64;
const WITHER: u32 = 128;
const PREY_FISH: u32 = 256; // イカ・魚・オタマジャクシ（水の中）
const SEA_FOE: u32 = 512; // ドラウンド・ガーディアン（水の中）
const HOGLIN: u32 = 1024; // 大人のホグリン（hoglin_huntable）
const ENDERMITE: u32 = 2048;
const ENDERMAN: u32 = 4096;
const FOLK: u32 = 8192; // 略奪者の仲間でないモブ（Johnny と名付けたヴィンディケーターの相手）

/// 名札の無いエンダーマイトが消えるまで（tick）
const MITE_LIFE: u64 = 2400;

/// 探し方: 相手・広さ・見えないといけない・見つける割合（10 tick に 1 回のうち。attack_interval の平均から）
#[derive(Clone, Copy)]
struct Hunt {
    want: u32,
    r: f32,
    see: bool,
    p: f32,
}

fn class_of(d: &MobDef) -> u32 {
    let fam = |f: &str| d.families.iter().any(|x| x == f);
    let mut c = 0;
    let mut on = |b: bool, v: u32| {
        if b {
            c |= v
        }
    };
    on(fam("irongolem"), GOLEM);
    on(fam("snowgolem"), SNOW);
    on(fam("villager") || d.id == "minecraft:villager_v2", VILLAGER);
    on(fam("wandering_trader"), TRADER);
    on(d.id == "minecraft:turtle", TURTLE);
    on(fam("piglin"), PIGLIN);
    on(fam("wither"), WITHER);
    on(d.id == "minecraft:hoglin", HOGLIN);
    on(fam("endermite"), ENDERMITE);
    on(fam("enderman"), ENDERMAN);
    on(fam("mob") && !fam("illager") && !fam("inanimate"), FOLK);
    on(fam("squid") || fam("fish") || fam("tadpole"), PREY_FISH);
    on(fam("drowned") || fam("guardian") || fam("guardian_elder"), SEA_FOE);
    c
}

fn hunt_of(id: &str) -> Option<Hunt> {
    let h = |want, r, p| Some(Hunt { want, r, see: true, p });
    match id.strip_prefix("minecraft:")? {
        "skeleton" | "stray" | "bogged" | "parched" => h(GOLEM | TURTLE, 16.0, 1.0),
        "wither_skeleton" => h(PIGLIN | GOLEM | TURTLE, 16.0, 1.0),
        "piglin_brute" => h(WITHER, 12.0, 1.0),
        "piglin" => h(WITHER | HOGLIN, 16.0, 1.0),
        "spider" | "cave_spider" => h(GOLEM | SNOW, 16.0, 0.1),
        "breeze" => h(GOLEM, 24.0, 1.0),
        "silverfish" => h(GOLEM | SNOW, 8.0, 0.2),
        // 略奪者の仲間は子の村人を襲わない（has_component is_baby が無いこと。BDS 1.26.70.3 12/25 bp/KaroEnd2: 4 種 × 2〜3 部屋とも 420 tick で 0 回。
        // 大人の村人は 29〜60 tick から殴る・撃つ）
        "evocation_illager" => h(GOLEM | SNOW | VILLAGER | TRADER, 20.0, 1.0),
        "pillager" => h(GOLEM | SNOW | VILLAGER | TRADER, 16.0, 1.0),
        "vindicator" => h(GOLEM | SNOW | VILLAGER | TRADER, 12.0, 1.0),
        "ravager" => h(GOLEM | VILLAGER | TRADER, 16.0, 1.0),
        "vex" => h(GOLEM | SNOW | VILLAGER | TRADER, 16.0, 1.0),
        "witch" => h(GOLEM | SNOW, 10.0, 1.0),
        // エンダーマン: 64 先のエンダーマイトを、見えていれば襲う（enderman.json。囮にした経験値トラップ）。人は目を見られた時だけ（ai.rs）
        "enderman" => h(ENDERMITE, 64.0, 1.0),
        "endermite" => h(ENDERMAN, 16.0, 1.0),
        "slime" => h(GOLEM | SNOW, 16.0, 1.0),
        "magma_cube" => h(GOLEM, 16.0, 1.0),
        "axolotl" => h(PREY_FISH | SEA_FOE, 8.0, 1.0),
        _ => None,
    }
}

/// 定義の番号ごとの（相手としての種類・探し方）
fn table() -> &'static Vec<(u32, Option<Hunt>)> {
    static T: OnceLock<Vec<(u32, Option<Hunt>)>> = OnceLock::new();
    T.get_or_init(|| super::tables().defs.iter().map(|d| if d.bpx.is_some() && d.custom.is_some() { (class_of(d), None) } else { (class_of(d), hunt_of(&d.id)) }).collect())
}

/// 仕返しするか（bp の hurt_by_target のある種類・その条件）
fn takes_revenge(m: &Mob, by: &MobDef) -> bool {
    let d = m.def();
    let fam = |f: &str| by.families.iter().any(|x| x == f);
    let id = d.id.strip_prefix("minecraft:").unwrap_or("");
    match id {
        // hurt_by_target が無い
        "slime" | "magma_cube" | "guardian" | "elder_guardian" | "phantom" | "sulfur_cube" | "goat" | "axolotl" | "creaking" => false,
        "zoglin" | "hoglin" => !m.is_baby(),
        "breeze" => !["skeleton", "stray", "zombie", "husk", "spider", "cavespider", "slime"].iter().any(|f| fam(f)),
        "evocation_illager" | "pillager" | "vindicator" | "ravager" => !fam("illager"),
        "shulker" => !fam("shulker"),
        "trader_llama" => !fam("trader_llama"),
        "iron_golem" => !fam("creeper"),
        "zombie" | "husk" | "frostbite" | "skeleton" | "stray" | "bogged" | "parched" | "spider" | "cave_spider" => !fam("breeze"),
        _ => true,
    }
}

/// モブ（by）に傷つけられた: 人に殴られたのと同じ怒り方・逃げ方をする
pub fn revenge(m: &mut Mobs, by: u64, to: u64, out: &mut Outbox, rng: &mut Rng) {
    let Some(bd) = m.list.get(&by).filter(|x| x.dead.is_none()).map(|x| x.def()) else { return };
    let Some(t) = m.list.get_mut(&to) else { return };
    if by == to || t.dead.is_some() || t.health <= 0.0 || t.stand.is_some() || t.hang.is_some() || t.boss {
        return;
    }
    if ai::is_llama(&t.def().id) {
        super::llama::hurt_by_mob(t, by);
        return;
    }
    // ゾンビピグリン: 前からの道（zhunt.rs。雪玉でも怒る。#1566）
    super::zhunt::revenge(t, by, out);
    if t.def().id == "minecraft:zombie_pigman" {
        return;
    }
    if !takes_revenge(t, bd) || t.def().bpx.is_some() && t.def().custom.is_some() {
        ai::on_hurt(t, None, rng);
        return;
    }
    if t.def().id == "minecraft:iron_golem" {
        if t.ai.x.owner.is_none() {
            t.ai.x.prey = Some(by);
            t.ai.x.cd2 = 0;
        }
        return;
    }
    // 人と戦っている間は乗り換えない。ウィッチだけは、仲間の薬の巻き添えになると、人を放ってそのウィッチと薬を投げ合う（witch.json の hurt_by_target は
    // 人を狙うより先。BDS 1.26.70.3 12/24 bp/KaroCs2: 4 体で人を囲ませて 420 tick、人に薬の効果が付いたのは 1〜5 回。前の KDS は 23〜24 回）
    if t.ai.target.is_some_and(|id| t.def().id != super::witch::ID || mob_of(id).is_some()) {
        return;
    }
    ai::on_hurt(t, Some(id_of(by)), rng);
    if t.ai.target == Some(id_of(by)) {
        set_foe(m, to, by);
    }
}

fn view(t: &Mob) -> PlayerView {
    let e = t.eye();
    PlayerView { id: id_of(t.rid), rid: t.rid, feet: t.pos, eye: e, yaw: t.yaw, pitch: 0.0, targetable: true, view_blocks: 64.0, pumpkin: false, dim: t.dim, held: String::new(), sleeping: None, invisible: false, armor: 0, half: t.def().width * t.scale() / 2.0, tall: t.size().1, gold: false, guarded: false, trading: None, sneaking: false, skull: 0 }
}

fn set_foe(m: &mut Mobs, h: u64, prey: u64) {
    let Some(v) = m.list.get(&prey).map(view) else { return };
    if let Some(x) = m.list.get_mut(&h) {
        x.ai.foe = Some(Box::new([v]));
    }
}

/// h に prey を狙わせる（ウィッチが襲撃の仲間へ薬を投げる: witch.rs）
pub(super) fn aim(m: &mut Mobs, h: u64, prey: u64) {
    set_foe(m, h, prey);
    let Some(x) = m.list.get_mut(&h).filter(|x| x.ai.foe.is_some()) else { return };
    x.ai.target = Some(id_of(prey));
    x.ai.goal = None;
    x.ai.path.clear();
}

fn d2(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn wet(m: &mut Mobs, shared: &Shared, dim: i32, p: [f32; 3]) -> bool {
    m.terrain_in(dim).is_water(shared, [p[0].floor() as i32, (p[1] + 0.1).floor() as i32, p[2].floor() as i32])
}

pub fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox, rng: &mut Rng, players: &[PlayerView]) {
    let now = m.tick;
    let tab = table();
    // 名札の無いエンダーマイトは 2 分で消える（BDS 1.26.70.3 12/25 bp/KaroEnd2: 2400 tick。名札つきは 2700 tick たっても残る。落とし物は無し）
    if now % 20 == 0 {
        let old: Vec<u64> = m.list.values().filter(|x| x.age >= MITE_LIFE && x.name.is_none() && x.def().id == "minecraft:endermite").map(|x| x.rid).collect();
        for r in old {
            m.remove(shared, r, out);
        }
    }
    // 1. 今の相手の位置を新しくする・いなくなったらやめる
    let busy: Vec<(u64, u64)> = m.list.values().filter(|x| x.ai.foe.is_some() || x.ai.target.is_some_and(|t| t & MARK != 0)).map(|x| (x.rid, x.ai.target.and_then(mob_of).unwrap_or(0))).collect();
    for (h, r) in busy {
        let x = &m.list[&h];
        let keep = x.def().follow.max(16.0) * 1.5;
        let v = m.list.get(&r).filter(|t| t.dead.is_none() && t.health > 0.0 && t.dim == x.dim && d2(t.pos, x.pos) <= keep * keep && x.dead.is_none()).map(view);
        let x = m.list.get_mut(&h).unwrap();
        match v {
            Some(v) => {
                if x.def().brain == Brain::Enderman {
                    x.ai.angry_until = x.ai.angry_until.max(x.age + 40);
                }
                match x.ai.foe.as_mut() {
                    Some(f) => f[0] = v,
                    None => x.ai.foe = Some(Box::new([v])),
                }
            }
            None => {
                x.ai.foe = None;
                if x.ai.target.is_some_and(|t| t & MARK != 0) {
                    // エンダーマイトを倒したエンダーマンは落ち着く（そのままだと、怒りの残りで近くの人を襲う）
                    if x.def().brain == Brain::Enderman {
                        x.ai.angry_until = x.age;
                        x.meta_dirty = true;
                    }
                    x.ai.target = None;
                    x.ai.goal = None;
                    x.ai.path.clear();
                }
            }
        }
    }
    // ウォーデン（newmob.rs の warden）: 嗅ぐ相手になるいちばん近いモブ・触れた相手・足音。
    // - 触れ始めたら怒り 80（minecraft.wiki/w/Warden の表: 統合版の contact は 80、Java は 35。1 多くするのは、同じ tick に 1 秒ごとの減りが来ても
    //   80 を割らないため）。毎 tick 見る（4 tick に 1 回だと、押されてすぐ離れる牛・村人に触れたのを見落とし、着いたのに襲わなかった）
    // - 足音: 16 以内のモブが 1.5 歩くごと（人の足音 sculk.rs と同じ）。壁は通り抜け、羊毛だけがさえぎる（BDS 1.26.70.3 12/23 Karo1223mW: 石の壁 1 枚の
    //   向こう 4 マスで動く牛へ 368・411 tick でソニックブーム・歩く人へ 371。羊毛の壁では 640 tick 何もしない。じっとしていれば石の壁でも襲わない）
    let wardens: Vec<u64> = m.list.values().filter(|x| x.def().id == "minecraft:warden" && x.dead.is_none() && x.ai.target.is_none() && matches!(x.ai.x.st, 0 | 5)).map(|x| x.rid).collect();
    for w in wardens {
        let x = &m.list[&w];
        let (pos, eye, dim, hw, h) = (x.pos, x.eye(), x.dim, x.def().width / 2.0, x.def().height);
        let touches = |p: [f32; 3], thw: f32, th: f32| (p[0] - pos[0]).abs() < hw + thw && (p[2] - pos[2]).abs() < hw + thw && p[1] < pos[1] + h && p[1] + th > pos[1];
        let mut touch: Vec<ConnId> = players.iter().filter(|p| p.targetable && p.dim == dim && touches(p.feet, 0.3, 1.8)).map(|p| p.id).collect();
        let (mut near, mut step): (Option<(f32, u64, [f32; 3])>, Option<(f32, u64, [f32; 3])>) = (None, None);
        let mut walked: Vec<(u64, [f32; 3], f32)> = Vec::new();
        for t in m.list.values() {
            if t.rid == w || t.dim != dim || t.dead.is_some() || t.def().id == "minecraft:warden" || t.stand.is_some() || t.hang.is_some() || t.def().vehicle.is_some() {
                continue;
            }
            let d = d2(t.pos, pos);
            if d > 24.0 * 24.0 {
                continue;
            }
            if near.is_none_or(|n| d < n.0) {
                near = Some((d, t.rid, t.pos));
            }
            if d <= 256.0 && !t.def().flies {
                let mut e = x.ai.x.walked.iter().find(|e| e.0 == t.rid).copied().unwrap_or((t.rid, t.pos, 0.75));
                let go = ((t.pos[0] - e.1[0]).powi(2) + (t.pos[2] - e.1[2]).powi(2)).sqrt();
                e = (t.rid, t.pos, if go > 4.0 { 0.0 } else { e.2 + go });
                if e.2 >= 1.5 {
                    e.2 = 0.0;
                    if step.is_none_or(|n| d < n.0) {
                        step = Some((d, t.rid, t.pos));
                    }
                }
                walked.push(e);
            }
            let (tw, th) = t.size();
            // モブは触れると押されて離れる（push.rs）ので、0.2 広く見る
            if d < 25.0 && touches(t.pos, tw / 2.0 + 0.2, th) {
                touch.push(id_of(t.rid));
            }
        }
        let step = step.filter(|s| !super::sculk::muffled(shared, dim, s.2, eye));
        // いなくなったモブへの怒りは忘れる
        let gone: Vec<ConnId> = x.ai.x.anger.iter().map(|a| a.0).filter(|a| mob_of(*a).is_some_and(|r| m.list.get(&r).is_none_or(|t| t.dead.is_some()))).collect();
        let Some(x) = m.list.get_mut(&w) else { continue };
        x.ai.x.anger.retain(|a| !gone.contains(&a.0));
        x.ai.x.nose = near.map(|n| n.2);
        x.ai.x.nose_id = near.map_or(0, |n| n.1);
        x.ai.x.walked = walked;
        for t in &touch {
            if !x.ai.x.touch.contains(t) {
                super::newmob::add_anger(x, *t, 81);
            }
        }
        x.ai.x.touch = touch;
        if let Some((_, r, at)) = step {
            super::newmob::warden_hear(x, at, Some(id_of(r)), false, out);
        }
        let top = x.ai.x.anger.iter().max_by_key(|a| a.1).filter(|a| a.1 >= 80).and_then(|a| mob_of(a.0));
        if let Some(r) = top {
            set_foe(m, w, r);
        }
    }
    // 2. 探す
    let seekers: Vec<u64> = m
        .list
        .values()
        .filter(|x| {
            (now + x.rid) % 10 == 3
                && x.dead.is_none()
                && x.age > 6
                && tab.get(x.def).is_some_and(|t| t.1.is_some())
                && x.ai.target.is_none_or(|t| t & MARK != 0)
                && x.ai.panic_until <= x.age
                && !x.tamed
        })
        .map(|x| x.rid)
        .collect();
    if seekers.is_empty() {
        return;
    }
    // Johnny がいる時だけ、ほかのモブ全部を相手の一覧に入れる
    let skip = if seekers.iter().any(|h| johnny(&m.list[h])) { 0 } else { FOLK };
    let prey: Vec<(u64, [f32; 3], [f32; 3], i32, u32)> = m
        .list
        .values()
        .filter_map(|t| {
            let c = tab.get(t.def)?.0 & !skip;
            if c == 0 || t.dead.is_some() || t.health <= 0.0 {
                return None;
            }
            let c = if t.is_baby() { c & !(VILLAGER | HOGLIN) } else { c & !TURTLE };
            Some((t.rid, t.pos, t.eye(), t.dim, c))
        })
        .collect();
    if prey.is_empty() {
        return;
    }
    let day = super::zhunt::is_day(shared);
    for h in seekers {
        let x = &m.list[&h];
        let Some(hunt) = tab[x.def].1 else { continue };
        let (pos, eye, dim, cur) = (x.pos, x.eye(), x.dim, x.ai.target.and_then(mob_of));
        let _dim = crate::game::dim::enter(dim);
        let id = x.def().id.as_str();
        // ピグリン: 子は戦わない・ホグリンは狩りの休みでない間だけ（piglin.rs）
        let pig = id == super::piglin::ID;
        if pig && x.is_baby() {
            continue;
        }
        let hunt = if johnny(x) { Hunt { want: FOLK, ..hunt } } else { hunt };
        let want = if pig && !super::piglin::hunts(x) { hunt.want & !HOGLIN } else { hunt.want };
        // 殴り返している間（怒り）は乗り換えない
        if cur.is_some_and(|c| !prey.iter().any(|t| t.0 == c && t.4 & hunt.want != 0)) || cur.is_none() && hunt.p < 1.0 && rng.f32() >= hunt.p {
            continue;
        }
        // ウーパールーパー: 仕留めたら 2 分は狩らない（attack_cooldown）・子は狩らない
        let sea = id == "minecraft:axolotl";
        let shy = sea || x.def().brain == Brain::Enderman;
        if sea && (x.is_baby() || x.ai.x.cd > x.age) {
            continue;
        }
        // エンダーマン: 出てすぐは狙わない（BDS 1.26.70.3 12/25 bp/KaroEnd1: 14〜50 先のエンダーマイトへ歩き出すのは出てから 22〜34 tick）
        if x.age < 20 && x.def().brain == Brain::Enderman {
            continue;
        }
        // クモは暗い所でだけ
        if day && hunt.p == 0.1 {
            let t = m.terrain_in(dim);
            if (eye[1] as i32) > t.sky_top(shared, eye[0].floor() as i32, eye[2].floor() as i32) {
                continue;
            }
        }
        // 近くに狙える人がいれば、そちらが先（近いほうを選ぶ）。人を自分から狙わないエンダーマン・ウーパールーパーは、人がそばにいてもかまわず狩る
        let man = players.iter().filter(|p| !shy && p.targetable && p.dim == dim).map(|p| d2(p.feet, pos)).fold(f32::MAX, f32::min);
        let mut c: Vec<_> = prey.iter().filter(|t| t.0 != h && t.3 == dim && t.4 & want != 0).map(|t| (d2(t.1, pos), t)).filter(|t| t.0 <= hunt.r * hunt.r && t.0 < man).collect();
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut got = None;
        for (_, t) in c.into_iter().take(4) {
            if t.4 & hunt.want & TURTLE != 0 && wet(m, shared, dim, t.1) || t.4 & hunt.want & (PREY_FISH | SEA_FOE) != 0 && !wet(m, shared, dim, t.1) {
                continue;
            }
            if hunt.see && !super::more::clear_line(m.terrain_in(dim), shared, eye, t.2) {
                continue;
            }
            got = Some(t.0);
            break;
        }
        let Some(r) = got.filter(|r| cur != Some(*r)) else { continue };
        let Some(x) = m.list.get_mut(&h) else { continue };
        if cur.is_none() {
            // 狙ってすぐは殴らない・撃たない（ai.rs の人のときと同じ）
            let d = x.def();
            let first = match d.brain {
                Brain::Ranged if ai::crossbow_mob(d) => 5,
                Brain::Ranged => (d.ranged.as_ref().map(|r| r.1).unwrap_or(1.0) * 20.0) as u32,
                _ => 14,
            };
            x.ai.attack_cd = x.ai.attack_cd.max(first);
            if !pig {
                send_to(out, &x.viewers, &said(x, if x.is_baby() { "mob.warning.baby" } else { "mob.warning" }, x.eye()));
            }
        }
        x.ai.target = Some(id_of(r));
        x.ai.goal = None;
        x.ai.path.clear();
        if d_is_spider(x) {
            x.ai.angry_until = x.ai.angry_until.max(x.age + 200);
        }
        // 口を開けて速く歩く（become_angry。襲う間は上の 1. で延ばす）
        if x.def().brain == Brain::Enderman {
            x.ai.angry_until = x.age + 40;
            x.meta_dirty = true;
        }
        set_foe(m, h, r);
        if dbg() {
            eprintln!("モブの戦い: {h} が {r} を狙う");
        }
    }
}

/// Johnny と名付けたヴィンディケーター（vindicator.json の nameable・vindicator_johnny）
fn johnny(m: &Mob) -> bool {
    m.name.as_deref() == Some("Johnny") && m.def().id == "minecraft:vindicator"
}

fn d_is_spider(m: &Mob) -> bool {
    m.def().brain == Brain::Spider
}

/// 動物の頭（ai.rs の型）で狩るもの: ウーパールーパー。true なら ai.rs はほかの考えをしない
pub fn think(m: &mut Mob, c: &mut ai::Ctx) -> bool {
    let dolphin = m.def().id == "minecraft:dolphin";
    if m.def().id != "minecraft:axolotl" && !dolphin {
        return false;
    }
    if dolphin && m.ai.angry_until <= m.age {
        m.ai.target = None;
    }
    let Some(p) = m.ai.target.filter(|t| t & MARK != 0 || dolphin).and_then(|id| c.players.iter().find(|p| p.id == id && p.targetable)).cloned() else { return false };
    // 水の中では高さも合わせて寄る（泳ぐのは swim.rs の follow）
    let reach = m.def().width / 2.0 + 0.8 + p.half;
    m.ai.look_at = Some(p.eye);
    if (p.feet[0] - m.pos[0]).abs() <= reach && (p.feet[2] - m.pos[2]).abs() <= reach && (p.feet[1] - m.pos[1]).abs() < 1.5 {
        m.ai.goal = None;
        m.ai.path.clear();
        if m.ai.attack_cd == 0 {
            m.ai.attack_cd = 20;
            // 攻撃 2（bp の axolotl.json の attack damage 2。BDS 1.26.70.3: イカ・魚・ガーディアンに 2）
            c.actions.push(Action::Melee { mob: m.rid, target: p.id, dmg: if dolphin { m.def().attack } else { 2.0 } });
        }
    } else {
        m.ai.goal = Some((p.feet, 1.0));
    }
    true
}

/// モブがモブを殴る（do_action の Melee・golem・zhunt・tame から）。傷の出来事に殴った者を付け、毒などの効果・仕返しも行う
#[allow(clippy::too_many_arguments)]
pub fn strike(m: &mut Mobs, by: u64, to: u64, dmg: f32, cause: &'static str, difficulty: i32, out: &mut Outbox, rng: &mut Rng) -> f32 {
    let Some(b) = m.list.get(&by) else { return 0.0 };
    let (pos, bd, pet) = (b.pos, b.def(), b.tamed);
    if crate::script::active() {
        crate::script::events::damager(crate::script::events::mdesc(b), None);
    }
    let Some(t) = m.list.get_mut(&to) else {
        crate::script::events::clear_damager();
        return 0.0;
    };
    if t.dead.is_some() {
        crate::script::events::clear_damager();
        return 0.0;
    }
    let dealt = t.hurt(dmg, &Hit { player: None, fire: false, from: Some(pos), kb: 0.0, cause }, out);
    if dealt <= 0.0 {
        return 0.0;
    }
    t.last_mob_hit = Some((bd.id.as_str(), pet, t.age));
    if cause == "entity_attack" {
        use crate::game::effects as fx;
        // 殴ると付く効果（人のときと同じもの: critters::on_melee_hit・ウィザースケルトンのウィザー 10 秒）
        match bd.id.as_str() {
            "minecraft:frostbite" => {
                t.add_effect(fx::FREEZING, 1, 60, true, out);
            }
            "minecraft:cave_spider" if difficulty >= 2 => {
                t.add_effect(fx::POISON, 0, if difficulty >= 3 { 300 } else { 140 }, true, out);
            }
            "minecraft:wither_skeleton" => {
                t.add_effect(fx::WITHER, 0, 200, true, out);
            }
            _ => {}
        }
    }
    let t_dead = t.dead.is_some() || t.health <= 0.0;
    if t_dead && bd.id == "minecraft:axolotl" {
        if let Some(b) = m.list.get_mut(&by) {
            b.ai.x.cd = b.age + 2400;
        }
    }
    // ヤギに突かれて仕返しするのは、決まった種類だけ（goat.rs）
    if cause != "ram_attack" || m.list.get(&to).is_some_and(|t| super::goat::answers(&t.def().id)) {
        revenge(m, by, to, out, rng);
    }
    dealt
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 人のほかを自分から狙う組（1.26.70 の entities の nearest_attackable_target）
    #[test]
    fn who_hunts_whom() {
        let t = super::super::tables();
        let hunts = |a: &str, b: &str| {
            let d = |n: &str| &t.defs[t.find(&format!("minecraft:{n}")).unwrap()];
            hunt_of(&d(a).id).is_some_and(|h| h.want & class_of(d(b)) != 0)
        };
        for (a, b) in [("enderman", "endermite"), ("endermite", "enderman"), ("slime", "iron_golem"), ("slime", "snow_golem"), ("magma_cube", "iron_golem"), ("axolotl", "cod")] {
            assert!(hunts(a, b), "{a} は {b} を襲う");
        }
        for (a, b) in [("enderman", "silverfish"), ("enderman", "iron_golem"), ("endermite", "cow"), ("magma_cube", "snow_golem"), ("vindicator", "cow")] {
            assert!(!hunts(a, b), "{a} は {b} を襲わない");
        }
        assert_eq!(hunt_of("minecraft:enderman").unwrap().r, 64.0);
        // Johnny の相手: 略奪者の仲間と、モブでない物は除く
        let folk = |n: &str| class_of(&t.defs[t.find(&format!("minecraft:{n}")).unwrap()]) & FOLK != 0;
        assert!(folk("cow") && folk("zombie") && !folk("pillager") && !folk("armor_stand"));
    }
}
