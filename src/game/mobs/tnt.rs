//! 火のついた TNT（minecraft:tnt のエンティティ）。
//! 動きはバニラ（Java の PrimedTnt・dragonfly の entity/tnt.go）にならう:
//! 出たときに横へ 0.02 のでたらめな向き・上へ 0.2、重さ 0.04、空気で 0.98 倍、地面に着いたら横 0.7 倍・縦 −0.5 倍。
//! 導火線は 80 tick（爆発に巻き込まれた TNT は 10〜39 tick）。爆発は今いる所で、強さ 4。
//! 体の箱は 0.98×0.98。クライアントへ送る位置は足元 + 0.49（箱の真ん中。dragonfly の NetworkOffset）。
//! 見せる相手は出たときにチャンクを持っている人（4 秒ほどで消えるので、あとから来た人には送らない）。
//!
//! 送り方は BDS 1.26.66 と同じ（12/7 自分の BDS に gt-join tntcap で入って撮った）:
//! - 火をつけたとき LevelEvent 1005（SoundFuse。ブロックの x+0.5・y・z+0.5）。爆発に巻き込まれた TNT・/summon では鳴らさない。
//! - AddActor は火のついていない形（フラグ 48・49、導火線 −1）で、すぐあとに SetActorData で全部（フラグ 10 火がついている・導火線）。
//! - そのあと毎 tick SetActorData で導火線（55）の残りだけ。クライアントはこの値で点滅・膨らむ（送らないと一度白くなるだけ）。
//! - tntexplodes が false なら火はつかない（赤石でもブロックのまま。爆発に巻き込まれたら壊れるだけでドロップしない）。
//!   すでに火のついた TNT（/summon など）は導火線が尽きると爆発せずに消える。

use super::*;
use crate::game::blocks::state;

pub struct Primed {
    pub rid: u64,
    /// 足元の中心
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub fuse: u32,
    pub dim: i32,
    pub on_ground: bool,
    sent_pos: [f32; 3],
    viewers: HashSet<ConnId>,
    /// /kill などで消された（次の tick に爆発せずに消える）
    pub gone: bool,
    /// 前の本体から引き継いだ（あとから入ってくる人にも見せる）
    resumed: bool,
}

const SIZE: f32 = 0.98;
/// 送る位置の高さのずれ
const OFFSET: f32 = 0.49;
pub const FUSE: u32 = 80;
/// 1 tick に爆発へ使ってよい時間（ms）
const BOOM_BUDGET_MS: u64 = 20;

impl Primed {
    pub fn center(&self) -> [f32; 3] {
        [self.pos[0], self.pos[1] + OFFSET, self.pos[2]]
    }
}

fn ty(w: &mut Writer, key: u32, t: u32) {
    w.varu32(key).varu32(t).u8(t as u8);
}

/// BDS の TNT の metadata（値の入っているものと見た目に関わるもの）。
/// ignited: フラグ 10（火がついている）を立てるか。fuse: 55 導火線の残り（火がついていなければ −1）。
/// scale（38）は BDS も AddActor にだけ入れる。
fn write_meta(w: &mut Writer, ignited: bool, fuse: i32, add: bool) {
    w.varu32(10 + add as u32);
    // 0 = フラグ: 10 火がついている・48 当たり判定・49 重力
    ty(w, 0, 7);
    w.vari64(if ignited { 1 << 10 } else { 0 } | (1 << 48) | (1 << 49));
    // 1 = StructuralIntegrity・4 = 名前・5 = 持ち主（なし）・7/42 = 息
    ty(w, 1, 2);
    w.vari32(1);
    ty(w, 4, 4);
    w.string("");
    ty(w, 5, 7);
    w.vari64(-1);
    ty(w, 7, 1);
    w.i16(300);
    if add {
        ty(w, 38, 3);
        w.f32(1.0);
    }
    ty(w, 42, 1);
    w.i16(300);
    // 53/54 = 体の幅と高さ
    ty(w, 53, 3);
    w.f32(SIZE);
    ty(w, 54, 3);
    w.f32(SIZE);
    // 55 = 導火線の残り（int。クライアントが点滅・膨らむ）
    ty(w, 55, 2);
    w.vari32(fuse);
    // 92 = フラグの 64 番から: 127 UsesLegacyFriction（BDS の TNT は立てている）
    ty(w, 92, 7);
    w.vari64(i64::MIN);
}

fn add_packet(t: &Primed) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(t.rid as i64).varu64(t.rid).string("minecraft:tnt");
        w.vec3(t.center()).vec3(t.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        write_meta(w, false, -1, true);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// SetActorData（39）: 全部（火がついた直後）
fn ignite_packet(t: &Primed) -> Vec<u8> {
    packet(39, |w| {
        w.varu64(t.rid);
        write_meta(w, true, t.fuse as i32, false);
        w.varu32(0).varu32(0);
        w.varu64(0);
    })
}

/// SetActorData（39）: 導火線の残りだけ（毎 tick）
fn fuse_packet(t: &Primed) -> Vec<u8> {
    packet(39, |w| {
        w.varu64(t.rid);
        w.varu32(1);
        ty(w, 55, 2);
        w.vari32(t.fuse as i32);
        w.varu32(0).varu32(0);
        w.varu64(0);
    })
}

/// tntexplodes が false なら TNT に火はつかない（BDS と同じ。ブロックを消す前に確かめること）
pub fn ignites(shared: &Shared) -> bool {
    shared.body.gamerules.bool("tntexplodes")
}

/// 火のついた TNT を出す（pos は足元の中心。vel が None ならバニラのはじめの動き）。
/// ブロックを消すのは呼ぶ側。
#[allow(clippy::too_many_arguments)]
pub fn spawn(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, pos: [f32; 3], fuse: u32, vel: Option<[f32; 3]>) -> u64 {
    let dim = crate::game::dim::current();
    let vel = vel.unwrap_or_else(|| {
        let a = rng.f32() * std::f32::consts::TAU;
        [-a.sin() * 0.02, 0.2, -a.cos() * 0.02]
    });
    let rid = shared.next_entity_id();
    let (cx, cz) = ((pos[0].floor() as i32) >> 4, (pos[2].floor() as i32) >> 4);
    let viewers: HashSet<ConnId> = sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk_in(dim, cx, cz)).map(|(&i, _)| i).collect();
    let t = Primed { rid, pos, vel, fuse, dim, on_ground: false, sent_pos: pos, viewers, gone: false, resumed: false };
    send_to(out, &t.viewers, &add_packet(&t));
    send_to(out, &t.viewers, &ignite_packet(&t));
    crate::script::events::other_spawned(rid, "minecraft:tnt", pos, dim);
    m.tnt.insert(rid, t);
    rid
}

/// 入れ替えで次の本体へ渡す形（古いものから。爆発の順のため）
pub fn to_nbt(m: &Mobs) -> Vec<Compound> {
    let mut v: Vec<&Primed> = m.tnt.values().filter(|t| !t.gone).collect();
    v.sort_unstable_by_key(|t| t.rid);
    let one = |t: &Primed| {
        let mut c = in_flight_nbt("tnt", t.dim, t.pos, t.vel);
        c.insert("Fuse", Value::Int(t.fuse as i32));
        c
    };
    v.into_iter().map(one).collect()
}

/// 前の本体で火のついていた TNT を、残りの導火線から続ける（今の次元で）
pub fn resume(m: &mut Mobs, shared: &Shared, c: &Compound) -> bool {
    let f3 = crate::game::entities::nbt_f3;
    let (Some(pos), Some(vel), Some(fuse)) = (f3(c, "Pos"), f3(c, "Motion"), c.int("Fuse")) else { return false };
    let rid = shared.next_entity_id();
    m.tnt.insert(rid, Primed { rid, pos, vel, fuse: fuse.max(0) as u32, dim: crate::game::dim::current(), on_ground: false, sent_pos: pos, viewers: HashSet::new(), gone: false, resumed: true });
    true
}

/// ブロックの位置 p の TNT に火をつけて出す（ブロックは呼ぶ側で消してあること）。導火線の音（LevelEvent 1005）つき。
/// tntexplodes が false なら呼ぶ側で止めること（ignites）。
pub fn spawn_at_block(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, p: [i32; 3], fuse: u32) -> u64 {
    let ev = pk::level_event(1005, [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], 0);
    out.broadcast(sessions, &ev, None);
    spawn_chained(m, shared, sessions, out, rng, p, fuse)
}

/// 爆発に巻き込まれた TNT（音なし。BDS も鳴らさない）
pub fn spawn_chained(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, p: [i32; 3], fuse: u32) -> u64 {
    spawn(m, shared, sessions, out, rng, [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5], fuse, None)
}

/// そのブロックは TNT か
pub fn is_tnt(shared: &Shared, r: u32) -> bool {
    state::name(&shared.blocks, r) == "minecraft:tnt"
}

/// 爆発に巻き込まれた TNT の導火線（10〜39 tick の一様。12/22 BDS 1.26.70.3: 256 個 ×3 回がどれも 11〜40 tick 後に消え、
/// 導火線 80 の /summon tnt は 81 tick 後に消えた。前は 10〜30）
pub fn chain_fuse(rng: &mut Rng) -> u32 {
    rng.range(10, 39) as u32
}

/// ワールドの TNT ブロックに火をつける（消して、知らせて、出す）。今の次元で。TNT でなければ false。
#[allow(clippy::too_many_arguments)]
pub fn ignite_block(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, p: [i32; 3], fuse: u32) -> bool {
    let Some(w) = shared.world() else { return false };
    let r = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    if !is_tnt(shared, r) || !ignites(shared) {
        return false;
    }
    if w.set_block(p, shared.air, &shared.blocks, shared.air, shared.fallback_block) {
        out.broadcast(sessions, &pk::update_block(p, shared.air), None);
    }
    spawn_at_block(m, shared, sessions, out, rng, p, fuse);
    true
}

/// 爆発に押される（v を足す）
pub fn push(t: &mut Primed, v: [f32; 3]) {
    t.vel = [0, 1, 2].map(|i| t.vel[i] + v[i]);
    t.on_ground = false;
}

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, difficulty: i32) {
    if m.tnt.is_empty() {
        return;
    }
    // /kill で消された分（爆発しない。BDS 1.26.70.3: kill @e で火のついた TNT も消える。12/10 までは @e に入っていなかった）
    let gone: Vec<u64> = m.tnt.values().filter(|t| t.gone).map(|t| t.rid).collect();
    for rid in gone {
        if let Some(t) = m.tnt.remove(&rid) {
            crate::script::events::owner_gone(rid);
            send_to(out, &t.viewers, &pk::remove_actor(t.rid as i64));
        }
    }
    let mut boom: Vec<u64> = vec![];
    {
        let Mobs { tnt, terrain, terrain_x, buf, .. } = m;
        for t in tnt.values_mut() {
            let _dim = crate::game::dim::enter(t.dim);
            let terrain = if t.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(t.dim).max(1) - 1] };
            if t.resumed {
                for i in newcomers(sessions, &mut t.viewers, t.dim, t.pos) {
                    out.push(i, add_packet(t));
                    out.push(i, ignite_packet(t));
                }
            }
            t.vel[1] -= 0.04;
            // クモの巣・粉雪の中では遅い（fluid_push::slowed）
            let (lo, hi) = ([t.pos[0] - OFFSET, t.pos[1], t.pos[2] - OFFSET], [t.pos[0] + OFFSET, t.pos[1] + SIZE, t.pos[2] + OFFSET]);
            let slow = crate::game::fluid_push::slowed(shared, &mut |q| terrain.block(shared, q), lo, hi);
            if let Some(k) = slow {
                t.vel = [t.vel[0] * k[0], t.vel[1] * k[1], t.vel[2] * k[0]];
            }
            let mv = physics::move_box(terrain, shared, t.pos, SIZE, SIZE, t.vel, buf, false);
            // ぶつかった軸の速さは消す
            let got = [mv.pos[0] - t.pos[0], mv.pos[1] - t.pos[1], mv.pos[2] - t.pos[2]];
            for i in 0..3 {
                if physics::blocked(t.pos[i], got[i], t.vel[i]) {
                    t.vel[i] = 0.0;
                }
            }
            t.pos = mv.pos;
            t.on_ground = mv.on_ground;
            t.vel = t.vel.map(|v| v * 0.98);
            if t.on_ground {
                t.vel = [t.vel[0] * 0.7, t.vel[1] * -0.5, t.vel[2] * 0.7];
            }
            if slow.is_some() {
                t.vel = [0.0; 3];
            }
            // 奈落（真ん中が下限の 16 マス下より下）では、爆発せずに消える
            if crate::world::terrain_gen::in_void(t.center()[1]) {
                t.fuse = 0;
            }
            t.fuse = t.fuse.saturating_sub(1);
            if t.fuse == 0 {
                boom.push(t.rid);
                continue;
            }
            send_to(out, &t.viewers, &fuse_packet(t));
            let moved: f32 = (0..3).map(|i| (t.pos[i] - t.sent_pos[i]).powi(2)).sum();
            if moved > 1e-6 {
                t.sent_pos = t.pos;
                let c = t.center();
                send_to(out, &t.viewers, &crate::proto::packets_cmd::move_actor_absolute(t.rid, c, t.on_ground as u8));
            }
        }
    }
    let explodes = shared.body.gamerules.bool("tntexplodes");
    // 大量の TNT が同じ tick に爆発すると 1 tick が数秒になる（12/7 実機）ので、1 tick の爆発に時間の枠を設ける。
    // 枠を超えた分は導火線 0 のまま次の tick へ（BDS も大量の TNT は数 tick に分かれる）。古いものから
    boom.sort_unstable();
    // 壊したブロックは、この tick の爆発の分をまとめて最後に送る
    m.boom_blocks = Some(vec![]);
    let started = std::time::Instant::now();
    for (n, rid) in boom.into_iter().enumerate() {
        if n > 0 && started.elapsed() > std::time::Duration::from_millis(BOOM_BUDGET_MS) {
            break;
        }
        let Some(t) = m.tnt.remove(&rid) else { continue };
        crate::script::events::owner_gone(rid);
        send_to(out, &t.viewers, &pk::remove_actor(t.rid as i64));
        let _dim = crate::game::dim::enter(t.dim);
        if crate::world::terrain_gen::in_void(t.center()[1]) {
            continue;
        }
        if !explodes {
            // tntexplodes が false: 爆発せずに消える
            continue;
        }
        // 爆発の中心は箱の下から 1/16（Java の getY(0.0625)。BDS の土の穴も 102 個で同じ）。傷の距離は箱の真ん中から（Mobs::boom_from）
        let c = [t.pos[0], t.pos[1] + SIZE * 0.0625, t.pos[2]];
        m.boom_from = Some((t.center(), true));
        m.boom_src = Some(serde_json::json!({ "id": t.rid.to_string(), "p": 0, "t": "minecraft:tnt", "l": t.pos, "d": t.dim, "n": "" }));
        m.boom_tnt = true;
        explode(m, shared, ents, sessions, out, rng, c, 4.0, true, difficulty, None);
        m.boom_tnt = false;
    }
    send_boom_blocks(m, sessions, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 引き継ぎのファイルを通しても、導火線の残り・位置・速さは同じまま続く
    #[test]
    fn primed_tnt_goes_on_after_handoff() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let file = std::env::temp_dir().join(format!("karo-tnt-{}.nbt", std::process::id()));
        let run = |swap_at: u32| {
            let mut e = Entities::default();
            spawn(&mut e.mobs, &sh, &HashMap::new(), &mut Outbox::new(), &mut Rng::new(), [4.5, -58.0, -7.5], FUSE, Some([0.02, 0.2, -0.01]));
            for t in 0..70 {
                if t == swap_at {
                    assert_eq!(e.handoff_save(&file, &sh, true, &[]).unwrap(), 1);
                    e = Entities::default();
                    assert_eq!(e.handoff_load(&file, &sh, &mut vec![]), 1);
                }
                let mut m = std::mem::take(&mut e.mobs);
                tick(&mut m, &mut e, &sh, &mut HashMap::new(), &mut Outbox::new(), &mut Rng::new(), 2);
                e.mobs = m;
            }
            let t = e.mobs.tnt.values().next().unwrap();
            (t.fuse, t.pos, t.vel)
        };
        let straight = run(u32::MAX);
        assert_eq!(straight.0, FUSE - 70);
        for t in [0, 1, 12, 69] {
            assert_eq!(run(t), straight, "{t} tick 目に入れ替え");
        }
        // 止めるとき（items = false）は渡さない
        let mut e = Entities::default();
        spawn(&mut e.mobs, &sh, &HashMap::new(), &mut Outbox::new(), &mut Rng::new(), [4.5, -58.0, -7.5], FUSE, None);
        assert_eq!(e.handoff_save(&file, &sh, false, &[]).unwrap(), 0);
        let _ = std::fs::remove_file(&file);
    }
}
