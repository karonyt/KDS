//! スライム・マグマキューブの大きさ（1・2・4）・分かれる・跳ぶ・スライムチャンクと沼の湧き。
//!
//! BDS（entities/slime.json・magma_cube.json）と同じにしたこと:
//! - 大きさは Variant（1 小・2 中・4 大）。湧いたとき（minecraft:entity_spawned）は 3 つから同じ重みで、spawn_small/medium/large で決まる。
//! - 大きさごとの値（slime_small/medium/large の component_groups）:
//!   スライム 体力 1/4/16・攻撃 0/2/4、マグマキューブ 体力 1/4/16・攻撃 3/4/6。当たり判定 0.52×大きさ。
//!   ドロップ: スライムは小だけ slime.json、マグマキューブは中・大だけ magma_cube.json。経験値は大きさ（プレイヤーが倒したとき）。
//! - 死ぬと 2〜4 体の半分の大きさに分かれる（1 は分かれない）。
//! - 見た目の大きさは Variant と幅・高さ（53/54）でクライアントが決める（scale は 1 のまま。BP に minecraft:scale が無い）。
//! - 跳ぶ: 地面にいて歩く先があれば、狙っている間は 0.16〜0.5 秒（マグマ 0.67〜2）、ふだんは 0.5〜1.5 秒（マグマ 2〜6）おきに跳ぶ。
//!
//! 自然湧き（統合版の決まり。spawn_rules の slime.json は湧く場所を書いていない）:
//! - スライムチャンク: チャンク座標から MT19937 の最初の値（種 = x×0x1f1f1f1f ^ z）% 10 == 0。y < 40 なら明るさを問わない。
//! - 沼（swamp・mangrove_swamp のタグ）: y 51〜69・夜・明るさ 7 以下で、月の満ち欠けの明るさの確率（満月 1・新月 0）。

use super::defs::{Brain, MobDef};
use super::Mob;
use crate::game::items::Rng;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// スライムかマグマキューブか（表の id で）
pub fn is_slime_id(id: &str) -> bool {
    matches!(id, "minecraft:slime" | "minecraft:magma_cube")
}

pub fn is_slime(m: &Mob) -> bool {
    is_slime_id(&m.def().id)
}

/// 大きさ（1・2・4）に丸める
pub fn size_of(v: i32) -> i32 {
    match v {
        i32::MIN..=1 => 1,
        2 | 3 => 2,
        _ => 4,
    }
}

/// 大きさごとの表（6 つだけ作って覚える）
pub fn sized(base: usize, size: i32) -> &'static MobDef {
    static CACHE: OnceLock<Mutex<HashMap<(usize, i32), &'static MobDef>>> = OnceLock::new();
    let size = size_of(size);
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
    if let Some(d) = c.get(&(base, size)) {
        return d;
    }
    let mut d: MobDef = super::tables().defs[base].clone();
    let magma = d.id == "minecraft:magma_cube";
    let i = match size {
        1 => 0,
        2 => 1,
        _ => 2,
    };
    d.health = [1.0, 4.0, 16.0][i];
    d.init_health = d.health;
    d.attack = if magma { [3.0, 4.0, 6.0][i] } else { [0.0, 2.0, 4.0][i] };
    d.width = 0.52 * size as f32;
    d.height = 0.52 * size as f32;
    // 歩く速さ（BDS の movement 0.3〜0.75 は跳んで進む値なので、歩く式に合わせて小さく）
    d.speed = if magma { [0.26, 0.29, 0.33][i] } else { [0.24, 0.27, 0.31][i] };
    d.angry_speed = d.speed;
    d.variant = size;
    d.brain = Brain::Melee;
    d.hostile = true;
    d.melee_speed = 1.2;
    d.melee_cd = 10;
    d.xp = (size, size);
    d.loot = match (magma, size) {
        (false, 1) => Some("loot_tables/entities/slime.json".into()),
        (true, 2 | 4) => Some("loot_tables/entities/magma_cube.json".into()),
        _ => None,
    };
    let d: &'static MobDef = Box::leak(Box::new(d));
    c.insert((base, size), d);
    d
}

/// 湧いたときの大きさ（出来事から。None = 読み込み: 保存の Variant を使う）
pub fn initial_size(event: Option<&str>, rng: &mut Rng) -> Option<i32> {
    let e = event?.trim_start_matches("minecraft:");
    Some(match e {
        "spawn_small" => 1,
        "spawn_medium" => 2,
        "spawn_large" => 4,
        _ => [1, 2, 4][rng.range(0, 2) as usize],
    })
}

/// Variant（大きさ）に合わせて表を付け替える。full なら体力を満タンに。
pub fn apply(m: &mut Mob, full: bool) {
    let size = size_of(m.variant);
    m.variant = size;
    m.stats = sized(m.def, size);
    if full {
        m.health = m.stats.health;
    } else {
        m.health = m.health.min(m.stats.health);
    }
    m.meta_dirty = true;
}

/// 跳ぶ（地面にいて歩く先があるとき）。ai.rs の考えから。
pub fn hop(m: &mut Mob, rng: &mut Rng) {
    if !m.on_ground || m.ai.goal.is_none() || m.ai.jump_cd > 0 {
        return;
    }
    let magma = m.def().id == "minecraft:magma_cube";
    let angry = m.ai.target.is_some();
    // jump_delay（秒）
    let (lo, hi) = match (magma, angry) {
        (false, true) => (0.16, 0.5),
        (false, false) => (0.5, 1.5),
        (true, true) => (0.67, 2.0),
        (true, false) => (2.0, 6.0),
    };
    // 跳ぶ強さ: BDS 1.26.70.3 で中サイズ（2）のマグマキューブは 0.52・スライムは 0.42（12/14 tick ごとに撮った。Java の 0.1×大きさではない）
    m.vel[1] = if magma { 0.42 + 0.05 * m.variant as f32 } else { 0.42 };
    m.ai.jump_cd = ((lo + rng.f32() * (hi - lo)) * 20.0) as u32 + 4;
}

/// 跳んだ・着地した知らせ（SetActorData の 24 ClientEvent・byte）。クライアントはこれで跳ぶ音（squish）と粒を出す。
/// BDS 1.26.70.3（12/17 撮影・平らな世界のスライム 3・マグマキューブ 2）: 地面を離れた tick に 2、着地した tick に 1 を、その 1 つだけ送る。
/// 前の KDS は送っておらず、跳んでも音と粒が出なかった
pub fn client_event(m: &Mob, ev: u8, out: &mut crate::game::players::Outbox) {
    let p = crate::proto::packets::packet(39, |w| {
        w.varu64(m.rid);
        w.varu32(1);
        w.varu32(24).varu32(0).u8(0);
        w.u8(ev);
        w.varu32(0).varu32(0);
        w.varu64(0);
    });
    super::send_to(out, &m.viewers, &p);
}

/// 倒れて分かれる子（呼ぶ側が出す）: n 体・表の番号・大きさ・位置・向き・次元
pub struct Split {
    pub n: i32,
    pub def: usize,
    pub size: i32,
    pub at: [f32; 3],
    pub yaw: f32,
    pub dim: i32,
}

/// 倒れた体が消える時に分かれる（スライム・マグマキューブは 2〜4 体、中の硫黄キューブは小 2 体）。
/// 子は全部、親のいたマスの真ん中に、親と同じ向きで、止まって出る（BDS 1.26.70.3 12/24 の記録で、大 4 体・中 1 体のマグマキューブと
/// 中の硫黄キューブ 1 体から出た 15 体。親が (15.96, 102.06, 19.48) なら 3 体とも (15.5, 102.5, 19.5)。スライムは測っていない）。
/// 前は親のまわりにばらけた所から上へ跳ねさせて出し、硫黄キューブは倒れた次の tick に分かれていた
pub fn split(m: &Mob, rng: &mut Rng) -> Option<Split> {
    let n = if is_slime(m) && m.variant > 1 {
        rng.range(2, 4)
    } else if m.def().special == super::newmob::Special::SulfurCube && m.variant == 2 {
        2
    } else {
        return None;
    };
    Some(Split { n, def: m.def, size: size_of(m.variant) / 2, at: m.pos.map(|v| v.floor() + 0.5), yaw: m.yaw, dim: m.dim })
}

/// MT19937 の最初の値（種 seed）
fn mt_first(seed: u32) -> u32 {
    let mut mt = [0u32; 398];
    mt[0] = seed;
    for i in 1..398 {
        mt[i] = 1812433253u32.wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30)).wrapping_add(i as u32);
    }
    let y = (mt[0] & 0x8000_0000) | (mt[1] & 0x7fff_ffff);
    let mut v = mt[397] ^ (y >> 1);
    if y & 1 != 0 {
        v ^= 0x9908_b0df;
    }
    let mut y = v;
    y ^= y >> 11;
    y ^= (y << 7) & 0x9d2c_5680;
    y ^= (y << 15) & 0xefc6_0000;
    y ^= y >> 18;
    y
}

/// 統合版のスライムチャンク（ワールドの種に関係なく、チャンク座標だけで決まる）
pub fn is_slime_chunk(cx: i32, cz: i32) -> bool {
    let seed = (cx as u32).wrapping_mul(0x1f1f_1f1f) ^ cz as u32;
    mt_first(seed) % 10 == 0
}

/// 月の明るさ（月の満ち欠け: 日 % 8。満月 1.0 → 新月 0）
pub fn moon_brightness(time: i64) -> f32 {
    const B: [f32; 8] = [1.0, 0.75, 0.5, 0.25, 0.0, 0.25, 0.5, 0.75];
    B[(time.div_euclid(24000)).rem_euclid(8) as usize]
}

/// その場所でスライムが湧けるか（地上の自然湧きから。light = 明るさ、swamp = 沼のタグ）
pub fn spawn_ok(x: i32, y: i32, z: i32, light: i32, swamp: bool, time: i64, rng: &mut Rng) -> bool {
    if y < 40 && is_slime_chunk(x >> 4, z >> 4) {
        // スライムチャンクでは 1/3 くらいをスライムに（ほかの敵と重みを分ける）
        return rng.range(0, 2) == 0;
    }
    if swamp && (51..=69).contains(&y) {
        let t = time.rem_euclid(24000);
        let night = (13000..23000).contains(&t);
        return night && rng.f32() < 0.5 && rng.f32() < moon_brightness(time) && light <= rng.range(0, 7);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mt19937_first() {
        // std::mt19937(5489) の最初の値は 3499211612
        assert_eq!(mt_first(5489), 3499211612);
    }

    #[test]
    fn slime_chunks() {
        let n = (-50..50).flat_map(|x| (-50..50).map(move |z| (x, z))).filter(|&(x, z)| is_slime_chunk(x, z)).count();
        // おおよそ 10%
        assert!((800..1200).contains(&n), "{n}");
    }

    /// 分かれる子: 親のいたマスの真ん中・親と同じ向き・半分の大きさ（BDS 1.26.70.3 12/24 の親の位置で）
    #[test]
    fn split_at_the_middle_of_the_cell() {
        let _ = crate::data::vanilla();
        let sh = crate::game::session::Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut m = super::super::Mobs::default();
        let mut rng = Rng::seeded(7);
        let mut parts = |id: &str, variant: i32, pos: [f32; 3]| {
            let rid = m.spawn(&sh, super::super::tables().find(id).unwrap(), pos, -37.97, false);
            let x = m.list.get_mut(&rid).unwrap();
            x.variant = variant;
            split(x, &mut rng)
        };
        for (id, big, n) in [("minecraft:slime", 4, 2..=4), ("minecraft:magma_cube", 4, 2..=4), ("minecraft:magma_cube", 2, 2..=4), ("minecraft:sulfur_cube", 2, 2..=2)] {
            let s = parts(id, big, [15.96, 102.06, 19.48]).unwrap();
            assert!(n.contains(&s.n), "{id} {}", s.n);
            assert_eq!((s.size, s.at, s.yaw, s.dim), (big / 2, [15.5, 102.5, 19.5], -37.97, 0), "{id}");
        }
        assert_eq!(parts("minecraft:slime", 2, [-0.2, 60.0, -3.7]).unwrap().at, [-0.5, 60.5, -3.5]);
        // 小は分かれない。ほかのモブも
        for id in ["minecraft:slime", "minecraft:magma_cube", "minecraft:sulfur_cube", "minecraft:zombie"] {
            assert!(parts(id, 1, [0.0; 3]).is_none(), "{id}");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(size_of(0), 1);
        assert_eq!(size_of(3), 2);
        assert_eq!(size_of(4), 4);
        assert_eq!(moon_brightness(0), 1.0);
        assert_eq!(moon_brightness(24000 * 4 + 100), 0.0);
    }
}
