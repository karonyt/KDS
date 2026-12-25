//! コンジット。
//!
//! - 形: まわり 3×3×3 のマスが全部水（自分のマスも。流れる水・水の入ったブロックも数える）で、その外の 3 つの輪（42 マス）に
//!   プリズマリン・プリズマリンレンガ・ダークプリズマリン・シーランタンが 16 以上あると動く。2 秒（40 tick）ごとに見直す。
//! - 効果: 動いている間、2 秒ごとに、コンジットの角から前後左右に 切り捨て(数 ÷ 7) × 16 マスの箱の中で水か雨に触れている人へ、コンジットパワー（13 秒）。
//! - 攻撃: 42 マスそろっていれば、2 秒ごとに、8 マス以内で水か雨に触れている敵 1 体へ魔法の傷 4。相手は、離れるか倒れるまで替えない。
//!   狙うのは family が monster の種類だけ（ホグリンは違う。ピグリンは monster だが狙われなかった）。ラクダハスク・スケルトンホース・ゾンビホース・ゾンビオウムガイは狙わない（統合版 26.0 から）。
//! - 見た目: ブロックエンティティ {id "Conduit", Active, Target} を、変わった時に送る。
//! - 音: 動き出した・止まった・動いている間 4 秒ごと（ambient）と 3〜5 秒ごと（short）・攻撃。
//!
//! 効果の長さ・間・箱の形（45,45 の角でも付き、±47.9 で付いて ±48.2 で付かない）・攻撃の間と傷と距離と種類は、BDS 1.26.70.3 で測った
//! （12/25 bp/KaroMsC1・KaroMsC2）。前は球で、角の人に付かなかった。
//! ほかの出典は minecraft.wiki「Conduit」（形・数と距離・傷・狙わない種類・統合版の音の表）と、Java 26.3 の ConduitBlockEntity（間・効果の長さ・
//! 相手の替え方・音の間）。音をサーバーが送るのは、焚き火とかまどの音を BDS が送る（mobs/campfire.rs）のと同じとみた。
//! 12/25 までは置けるだけで、何も起きなかった。
//!
//! 軽さ: 覚えるのは、コンジットの入ったチャンクを読んだ時と、置かれた時だけ（world/watch.rs）。見るのは、104 マス以内に人がいる物だけ。

use super::blocks::{self, state};
use super::effects;
use super::entities::Entities;
use super::items::Rng;
use super::mobs::{Hit, Mob};
use super::players::Outbox;
use super::session::{Session, Shared, State};
use super::survival;
use crate::nethernet::server::ConnId;
use crate::proto::nbt::Value;
use crate::world::watch::{self, Lamp};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

type P = [i32; 3];

/// 見直す間（tick）
const EVERY: u64 = 40;
/// 動くのに要る数・攻撃を始める数（輪が全部そろった数）
const MIN: usize = 16;
const FULL: usize = 42;
/// 攻撃の届く距離・傷
const REACH: i32 = 8;
const DAMAGE: f32 = 4.0;
/// 効果の長さ（tick）
const POWER_TICKS: i32 = 260;
/// くり返しの音を送る距離
const HEARD: f32 = 32.0;

#[derive(Default)]
struct Conduit {
    active: bool,
    /// 狙っている敵
    target: Option<u64>,
    /// 次に短い音を出す tick
    short: u64,
}

static ALL: LazyLock<Mutex<HashMap<(i32, P), Conduit>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 見るマス（コンジットから）。頭の 27 が水の要る所、残りの 42 が輪（x・y・z それぞれが 0 の面の、5×5 の縁）
static CELLS: LazyLock<Vec<P>> = LazyLock::new(|| {
    let cube = |r: i32| (-r..=r).flat_map(move |x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| [x, y, z])));
    let edge = |a: i32, b: i32| a.abs() == 2 || b.abs() == 2;
    let ring = cube(2).filter(|&[x, y, z]| x == 0 && edge(y, z) || y == 0 && edge(x, z) || z == 0 && edge(x, y));
    cube(1).chain(ring).collect()
});
const WET_CELLS: usize = 27;

/// 輪にそろっている数（水が足りなければ 0）
fn frame(shared: &Shared, p: P) -> usize {
    let Some(w) = shared.world() else { return 0 };
    let ps: Vec<P> = CELLS.iter().map(|c| [p[0] + c[0], p[1] + c[1], p[2] + c[2]]).collect();
    let mut got = vec![(shared.air, shared.air); ps.len()];
    w.layers_many(&ps, &mut got, &shared.blocks, shared.air, shared.fallback_block);
    if !got[..WET_CELLS].iter().all(|&l| survival::watery(shared, l)) {
        return 0;
    }
    got[WET_CELLS..].iter().filter(|l| matches!(state::short(&shared.blocks, l.0), "prismarine" | "prismarine_bricks" | "dark_prismarine" | "sea_lantern")).count()
}

/// 効果の届く半径
fn range(n: usize) -> i32 {
    (n / 7) as i32 * 16
}

/// 人の目の所 a が、コンジットの角 p から r の箱の中か（BDS: 半径 48 で、足元が 49 下の人にも付く）
fn boxed(a: [f32; 3], p: P, r: i32) -> bool {
    (0..3).all(|i| (a[i] - p[i] as f32).abs() < r as f32)
}

/// 足元 a と、コンジットの角 p の距離が r より近いか（BDS: ゾンビは -7.5,0,0.5 で狙われ、7.5,0,3.5・8.5,0,0.5・-8.5,0,0.5 で狙われない）
fn closer(a: [f32; 3], p: P, r: i32) -> bool {
    (0..3).map(|i| (a[i] - p[i] as f32).powi(2)).sum::<f32>() < (r as f32).powi(2)
}

fn near(s: &Session, d: i32, p: P) -> bool {
    s.state == State::InGame && s.dim == d && (s.position[0] - p[0] as f32).abs() < 104.0 && (s.position[2] - p[2] as f32).abs() < 104.0
}

/// 読んだチャンクの物と、置かれた物を覚える。壊された物は忘れる
fn learn(shared: &Shared) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| watch::lamp_rid(watch::CONDUIT, shared.blocks.default_of("minecraft:conduit").map_or(0, |b| b.network_hash)));
    let (chunks, news) = watch::lamp_take(watch::CONDUIT);
    if chunks.is_empty() && news.is_empty() {
        return;
    }
    let mut all = ALL.lock().unwrap();
    for (d, cx, cz) in chunks {
        let Some(w) = shared.world_in(d) else { continue };
        for be in w.block_entities_in(cx, cz, &shared.blocks, shared.fallback_block).iter().filter(|b| b.str("id") == Some("Conduit")) {
            let (Some(x), Some(y), Some(z)) = (be.int("x"), be.int("y"), be.int("z")) else { continue };
            // 動いていた物は、読み直しただけでは音を出さない
            all.entry((d, [x as i32, y as i32, z as i32])).or_insert_with(|| Conduit { active: be.int("Active").unwrap_or(0) != 0, ..Default::default() });
        }
    }
    for (d, p, what) in news {
        if what == Lamp::Gone {
            all.remove(&(d, p));
        } else {
            all.entry((d, p)).or_default();
        }
    }
}

/// 毎 tick（main から）
pub fn tick(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &mut Entities, out: &mut Outbox, rng: &mut Rng, now: u64) {
    learn(shared);
    let look = now % EVERY == 0;
    ALL.lock().unwrap().retain(|&(d, p), c| {
        if !(look || c.active) || !sessions.values().any(|s| near(s, d, p)) {
            return true;
        }
        let _dim = super::dim::enter(d);
        if look && !work(c, d, p, sessions, shared, ents, out, rng) {
            return false;
        }
        if c.active {
            let at = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
            if now % 80 == 0 {
                blocks::sound_near("conduit.ambient", at, HEARD, sessions, out);
            }
            if now >= c.short {
                c.short = now + 60 + rng.below(40) as u64;
                blocks::sound_near("conduit.short", at, HEARD, sessions, out);
            }
        }
        true
    });
}

/// 2 秒ごとの見直し。コンジットでなくなっていたら false
#[allow(clippy::too_many_arguments)]
fn work(c: &mut Conduit, d: i32, p: P, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &mut Entities, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(b) = shared.world().and_then(|w| w.block_at(p, &shared.blocks, shared.air, shared.fallback_block)) else { return true };
    if state::short(&shared.blocks, b) != "conduit" {
        return false;
    }
    let n = frame(shared, p);
    let (was, before) = (c.active, c.target);
    c.active = n >= MIN;
    if c.active != was {
        out.broadcast(sessions, &blocks::sound(if c.active { "conduit.activate" } else { "conduit.deactivate" }, p, -1), None);
    }
    if c.active {
        for s in sessions.values_mut() {
            if near(s, d, p) && !s.dead && s.game_mode != 6 && boxed(s.position, p, range(n)) && survival::wet(s, shared) {
                s.add_effect(effects::CONDUIT_POWER, 0, POWER_TICKS, true);
            }
        }
    }
    c.target = if n >= FULL { prey(before, d, p, shared, ents, rng) } else { None };
    if let Some(m) = c.target.and_then(|r| ents.mobs.list.get_mut(&r)) {
        out.broadcast(sessions, &blocks::sound_at("conduit.attack", m.center(), -1), None);
        m.hurt(DAMAGE, &Hit { player: None, fire: false, from: None, kb: 0.0, cause: "magic" }, out);
    }
    if c.active != was || c.target != before {
        show(shared, sessions, out, p, c, c.active != was);
    }
    true
}

/// 狙う種類か。独自モブは狙わない（BDS は決まった種類の敵だけとみた。独自モブは測っていない）
fn foe(m: &Mob) -> bool {
    let d = m.def();
    d.custom.is_none() && d.families.iter().any(|f| f == "monster") && !matches!(d.id.as_str(), "minecraft:piglin" | "minecraft:camel_husk" | "minecraft:zombie_horse" | "minecraft:zombie_nautilus")
}

/// 次に傷つける相手。今の相手が倒れたか離れたら、選び直すのは次の見直しから
fn prey(now: Option<u64>, d: i32, p: P, shared: &Shared, ents: &Entities, rng: &mut Rng) -> Option<u64> {
    let list = &ents.mobs.list;
    let alive = |m: &Mob| m.dim == d && m.dead.is_none() && m.health > 0.0;
    if let Some(r) = now {
        return list.get(&r).filter(|m| alive(m) && closer(m.pos, p, REACH)).map(|_| r);
    }
    let found: Vec<u64> = list.values().filter(|m| alive(m) && foe(m) && closer(m.pos, p, REACH) && survival::wet_at(shared, d, m.pos, m.size().1)).map(|m| m.rid).collect();
    (!found.is_empty()).then(|| found[rng.below(found.len() as i32) as usize])
}

/// 見た目（殻が開いて風が回る・狙っている相手への線）を送る。save: ブロックエンティティにも書く（相手は書かない。読み直すと番号が合わない）
fn show(shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, p: P, c: &Conduit, save: bool) {
    let Some(w) = shared.world() else { return };
    let mut be = w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some("Conduit")).or_else(|| crate::world::source::shown_be_compound("conduit")).unwrap_or_default();
    be.insert("Active", Value::Byte(c.active as i8));
    be.insert("Target", Value::Long(-1));
    for (k, v) in ["x", "y", "z"].into_iter().zip(p) {
        be.insert(k, Value::Int(v));
    }
    if save {
        w.set_block_entity(p, Some(be.clone()), &shared.blocks, shared.fallback_block);
    }
    be.insert("Target", Value::Long(c.target.map_or(-1, |r| r as i64)));
    out.broadcast(sessions, &blocks::block_actor_data(p, &be), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 水の 27 マスと、輪の 42 マス（重なりなし・輪はどれも 2 離れた面の上）
    #[test]
    fn cells_are_core_and_rings() {
        assert_eq!(CELLS.len(), WET_CELLS + FULL);
        let set: std::collections::HashSet<P> = CELLS.iter().copied().collect();
        assert_eq!(set.len(), CELLS.len());
        assert!(CELLS[..WET_CELLS].iter().all(|c| c.iter().all(|v| v.abs() <= 1)));
        assert!(CELLS[WET_CELLS..].iter().all(|c| c.iter().any(|v| v.abs() == 2) && c.contains(&0)));
    }

    /// 数と半径（minecraft.wiki の表: 16 で 32・21 で 48・28 で 64・35 で 80・42 で 96）
    #[test]
    fn range_by_count() {
        assert_eq!([16, 20, 21, 27, 28, 35, 41, 42].map(range), [32, 32, 48, 48, 64, 80, 80, 96]);
    }

    #[test]
    fn reach_like_bds() {
        assert!(closer([-7.5, 0.0, 0.5], [0; 3], 8) && closer([5.5, 0.0, 3.5], [0; 3], 8));
        assert!(!closer([7.5, 0.0, 3.5], [0; 3], 8) && !closer([8.5, 0.0, 0.5], [0; 3], 8) && !closer([-8.5, 0.0, 0.5], [0; 3], 8));
        assert!(boxed([45.0, 0.0, 45.0], [0; 3], 48) && boxed([-47.9, 0.0, 0.0], [0; 3], 48));
        assert!(boxed([16.5, -49.0 + 1.62, 16.5], [0; 3], 48));
        assert!(!boxed([48.2, 0.0, 0.0], [0; 3], 48) && !boxed([-48.2, 0.0, 0.0], [0; 3], 48));
    }
}
