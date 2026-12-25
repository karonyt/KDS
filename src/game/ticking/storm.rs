//! 雷雨のあいだの落雷。12/22 まで KDS は、雷雨でも雷が 1 つも落ちなかった（/summon と召雷だけ）。
//! minecraft.wiki「Lightning」（統合版も同じと書いてある）: 動いているチャンク 1 つにつき、毎 tick 1/100,000 で 1 回。
//! 場所はチャンクの中のでたらめな列のいちばん上。まわり 3 マスに空の見える生き物がいればその中の 1 つへ、
//! 64 マス（統合版）の中に避雷針があればそこへ。雪・砂漠など雨の降らない所には落ちない。火はノーマル以上（mobs/lightning.rs）。
//! 骨の馬の罠は mobs/horse_trap.rs（避雷針に落ちた雷では出ない: wiki の Skeleton Horse）。
use super::*;

/// 避雷針が引き寄せる広さ（チャンク。64 マス）
const ROD_CHUNKS: i32 = 4;

pub fn tick(tk: &mut Tk, near: &[(i32, i32)]) {
    if tk.w.dim != 0 || near.is_empty() {
        return;
    }
    {
        let Ok(w) = tk.sh.ws.weather.lock() else { return };
        if !(w.rain && w.thunder) {
            return;
        }
    }
    // チャンクごとに振らず、まとめて 1 回だけ振る（当たる割合は同じ）
    // KARO_TEST_LIGHTNING=倍率 は試験用（回数を増やす）
    static MUL: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let mul = *MUL.get_or_init(|| std::env::var("KARO_TEST_LIGHTNING").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0));
    if tk.rng.f32() * 100_000.0 >= near.len() as f32 * mul {
        return;
    }
    let (cx, cz) = near[(tk.rng.next() % near.len() as u64) as usize];
    let (x, z) = (cx * 16 + (tk.rng.next() % 16) as i32, cz * 16 + (tk.rng.next() % 16) as i32);
    let s = tk.sh;
    let Some(top) = tk.w.top_y(x, z, &s.blocks, s.air, s.fallback_block) else { return };
    let mut at = [x as f32 + 0.5, top as f32 + 1.0, z as f32 + 0.5];
    if !nature::rained_on(tk, [x, top, z]) {
        return;
    }
    let rod = rod_near(tk, [x, top, z]);
    if let Some(rod) = rod {
        // BDS 1.26.70.3 12/22・bp/KaroRodC: 雷は針のマスの角（x・y・z の整数の所）に出る
        at = [rod[0] as f32, rod[1] as f32, rod[2] as f32];
    } else {
        let close = |p: [f32; 3]| (p[0] - at[0]).abs() <= 3.0 && (p[2] - at[2]).abs() <= 3.0 && p[1] >= at[1] - 3.0;
        let mut who: Vec<[f32; 3]> = tk.sessions.values().filter(|o| o.state == State::InGame && !o.dead && o.dim == 0 && o.game_mode != 6).map(|o| [o.position[0], o.position[1] - 1.62, o.position[2]]).filter(|p| close(*p)).collect();
        who.extend(tk.ents.mobs.list.values().filter(|m| m.dim == 0 && m.dead.is_none() && close(m.pos)).map(|m| m.pos));
        who.retain(|p| light::sees_sky(tk, [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32]));
        if !who.is_empty() {
            at = who[(tk.rng.next() % who.len() as u64) as usize];
        }
    }
    let mut m = std::mem::take(&mut tk.ents.mobs);
    crate::game::mobs::lightning::strike(&mut m, s, tk.sessions, tk.out, at, None);
    if rod.is_none() {
        crate::game::mobs::horse_trap::after_storm(&mut m, s, at);
    }
    tk.ents.mobs = m;
    tk.forget();
}

/// 64 マスの中の、上に当たり箱のある物が無い避雷針のうちいちばん近い物（BDS 1.26.70.3 12/22・bp/KaroRodC:
/// 真上がガラスだと寄らず、クモの巣なら寄る。前は空の明るさで見ていて、ガラスでふさいだ針にも寄った）
fn rod_near(tk: &mut Tk, p: [i32; 3]) -> Option<[i32; 3]> {
    use std::sync::OnceLock;
    static RODS: OnceLock<HashSet<u32>> = OnceLock::new();
    let s = tk.sh;
    let rods = RODS.get_or_init(|| s.blocks.states.iter().filter(|b| b.name.ends_with("lightning_rod")).map(|b| b.network_hash).collect());
    let mut found: Vec<(i32, [i32; 3])> = vec![];
    for cx in (p[0] >> 4) - ROD_CHUNKS..=(p[0] >> 4) + ROD_CHUNKS {
        for cz in (p[2] >> 4) - ROD_CHUNKS..=(p[2] >> 4) + ROD_CHUNKS {
            if !tk.w.chunk_has_any(cx, cz, rods, &s.blocks, s.fallback_block) {
                continue;
            }
            for q in tk.w.find_block_positions(cx, cz, rods, &s.blocks, s.fallback_block) {
                let d = (q[0] - p[0]).pow(2) + (q[2] - p[2]).pow(2) + (q[1] - p[1]).pow(2);
                if d <= 64 * 64 {
                    found.push((d, q));
                }
            }
        }
    }
    found.sort();
    found.into_iter().map(|x| x.1).find(|q| {
        let top = tk.w.top_y(q[0], q[2], &s.blocks, s.air, s.fallback_block).unwrap_or(q[1]);
        (q[1] + 1..=top).all(|y| {
            let r = tk.get([q[0], y, q[2]]);
            r == tk.air() || s.tables.blocks.get(&r).is_some_and(|b| b.boxes.is_empty())
        })
    })
}

/// 雷でつける火（mobs/lightning.rs の strike が頼む）。空気で、下が固いか隣が燃える物のマスだけにつく。領土などの差し止めは tk.set が聞く
pub fn fires(tk: &mut Tk) {
    let mine: Vec<[i32; 3]> = {
        let mut f = crate::game::mobs::lightning::FIRES.lock().unwrap();
        if f.is_empty() {
            return;
        }
        let d = tk.w.dim;
        let mine = f.iter().filter(|x| x.0 == d).map(|x| x.1).collect();
        f.retain(|x| x.0 != d);
        mine
    };
    tk.kc = super::KB_FIRE;
    for p in mine {
        nature::start_fire(tk, p);
    }
    tk.kc = 0;
}
