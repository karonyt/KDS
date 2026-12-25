//! 前哨基地の略奪者の湧き（統合版の「構造物の湧き」。12/20 運営「前哨基地トラップなんも湧かなくなってる」）。
//!
//! KDS はネザー要塞（nether_spawn.rs の fortress_spawn）と海底神殿の湧きは作っていたが、前哨基地は作っていなかった
//! （略奪者はパトロール raid.rs だけ）。BDS の spawn_rules/pillager.json は中身が無く、前哨基地の湧きはエンジンの決まり。
//!
//! 仕様（minecraft.wiki Pillager_Outpost「Mobs」の Bedrock）:
//! - "pillagers spawn at the highest available position in up to 4 columns depending on which direction the structure generates"
//!   （東西向き 2 列・北 4 列・南 1 列。最初の列は塔の真ん中から宝箱の方へ斜め 1 つ、ほかは 8 ブロック東・南・南東）
//! - "beginning from the bottom floor and extending vertically up to 18 blocks"
//! - "Pillagers spawn on the northwest corner of a block and require a clear 2×2×2 area for spawning"
//! - "pillagers can also spawn on spots in the outbuildings of the outpost"
//! - 明るさの決まりは統合版には書かれていない（Java は 8 以下）。統合版のトラップは昼でも湧くので、明るさは見ない。
//!
//! 湧き場所の列: 移る前の BDS ワールドのチャンクの tag 0x77（構造物の箱。"minecraft:pillager_outpost"）の、部品の箱（印 0）の
//! チャンクで切った箱ごとに、真ん中の 1 列（tools/fortress-spots/aabb.py と同じ作り。要塞と同じく <ワールド>/outpost-spots.txt）。
//! 資源5 の記録で、塔の箱（例 x529〜544・z2673〜2688・y184〜205）をチャンクで切った 4 つの真ん中が (536,2680)・(544,2680)・
//! (536,2688)・(544,2688) で、wiki の「8 ブロック東・南・南東の 4 列」と合う。
//! KDS が作った前哨基地は、地形生成の前哨基地の塔と建物の箱から同じ形で列を出す（worldgen::server::OUTPOST_SPOTS・structure/outpost.rs）:
//! - 表が無く、KDS が新しく作ったワールド（kwf.json の source "new"。資源4 は 12/15 に作り直し）は、どのチャンクも。
//! - 表のある鯖（BDS から移ったワールド）は、表に無いチャンクのうち KDS が作った物だけ（移る前の BDS のチャンクは、チャンクの記録の種類で
//!   見分けられる。source.rs made_by_kds）。12/24 まではここで湧かせておらず、移ったあとにできた前哨基地は略奪者が 0 だった（#1560）。
//!
//! 試し方はネザー要塞と同じ（チャンクごとに 1 tick 11/4000・いちばん近い人の番・24〜44 ブロック・まわり 9×9 チャンクの敵 17 未満・平和では湧かない）。

use super::*;

/// 前哨基地の湧き場所（<ワールド>/outpost-spots.txt）。「S x z 下y 上y」= 湧き場所の列、「D cx cz」= 前哨基地の箱のあるチャンク
pub(super) struct Spots {
    pub by_chunk: HashMap<(i32, i32), Vec<[i32; 4]>>,
}

static SPOTS: std::sync::OnceLock<Option<Spots>> = std::sync::OnceLock::new();

pub(super) fn parse(text: &str) -> Spots {
    let mut o = Spots { by_chunk: HashMap::new() };
    for l in text.lines() {
        let mut it = l.split_whitespace();
        let kind = it.next();
        let v: Vec<i32> = it.filter_map(|x| x.parse().ok()).collect();
        if let (Some("S"), &[x, z, a, b]) = (kind, v.as_slice()) {
            let e = o.by_chunk.entry((x >> 4, z >> 4)).or_default();
            let s = [x, z, a.min(b), a.max(b)];
            if !e.contains(&s) {
                e.push(s);
            }
        }
    }
    o
}

/// 表（outpost-spots.py）の列を、本家で湧いた所に合わせる（BDS 1.26.70.3 12/25 bp/KaroOp3・KaroOp4）:
/// - 高さは箱のいちばん上のマスを除く。表の上の y は塔が下 +21・建物は下 +18 と書いてあり、そのままだと塔やテントの屋根の上に湧いた（#1560）。
///   建物の箱は高さ 3〜5 なので下 +4 まで。置かれなかった建物（63〜319）はそのまま
/// - 塔がチャンクの幅いっぱいの時の真ん中は 8。表は正の座標で 7 になっている（端の合計が奇数の時の切り捨て）
fn like_bds(mut o: Spots) -> Spots {
    for v in o.by_chunk.values_mut() {
        for s in v.iter_mut() {
            match s[3] - s[2] {
                21 => {
                    s[3] -= 1;
                    for c in &mut s[..2] {
                        *c += (*c > 0 && *c & 15 == 7) as i32;
                    }
                }
                18 => s[3] = s[2] + 4,
                _ => {}
            }
        }
    }
    o
}

fn spots(shared: &Shared) -> Option<&'static Spots> {
    SPOTS
        .get_or_init(|| {
            let path = shared.players_dir.parent()?.join("outpost-spots.txt");
            let text = std::fs::read_to_string(&path).ok()?;
            let o = like_bds(parse(&text));
            crate::console::log(crate::console::Level::Info, &format!("[karo] 前哨基地: 湧き場所 {} 列・{} チャンク（{}）", o.by_chunk.values().map(Vec::len).sum::<usize>(), o.by_chunk.len(), path.display()));
            Some(o)
        })
        .as_ref()
}

/// KDS が新しく作ったワールドか（<ワールド>/kwf.json の "source" が "new"。karo-world reset・空のフォルダから作ったもの）
pub(super) fn new_world(shared: &Shared) -> bool {
    static NEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NEW.get_or_init(|| {
        let Some(dir) = shared.players_dir.parent() else { return false };
        let v: serde_json::Value = std::fs::read_to_string(dir.join("kwf.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        v["source"].as_str() == Some("new")
    })
}

/// 列の上から下へ、最初に湧ける高さ（いちばん高い所）。北西の角に立つので、角のまわり 2×2 の列で 2 段が空いていて、
/// 足もと（x, z の 1 マス）が湧ける床
pub(super) fn find_y(t: &mut Terrain, sh: &Shared, x: i32, z: i32, y0: i32, y1: i32) -> Option<i32> {
    let cells = [(0, 0), (-1, 0), (0, -1), (-1, -1)];
    let mut y = y1;
    while y >= y0 {
        // 足のマスの雪の層は空と同じに見る（spawn::stand）
        let clear = cells.iter().all(|&(dx, dz)| (t.passable(sh, [x + dx, y, z + dz]) || super::spawn::snow_top(t, sh, [x + dx, y, z + dz]).is_some()) && t.passable(sh, [x + dx, y + 1, z + dz]));
        if clear {
            let below = [x, y - 1, z];
            if t.standable(sh, below) && super::spawn::floor_ok(t, sh, below) {
                return Some(y);
            }
        }
        y -= 1;
    }
    None
}

/// 前哨基地の湧き（地上。mod.rs から 1 人ずつ 10 tick に 1 回）
pub fn spawn(m: &mut Mobs, shared: &Shared, players: &[PlayerView], all: &[PlayerView], rng: &mut Rng, difficulty: i32, tick_dist: i32) {
    if difficulty == 0 || m.spawn_full() {
        return;
    }
    // 表のある鯖（BDS から移ったワールド）は、表と、表に無いチャンクのうち KDS が作った前哨基地。表が無く、KDS が新しく作ったワールド
    // （kwf.json の source が "new"。資源4 など）は地形生成の前哨基地。どちらでもない鯖（表を置いていない移ったワールド）は湧かせない
    // （地形生成の場所が昔の地形と合う保証が無い）
    let sp = spots(shared);
    if sp.is_none() && !new_world(shared) {
        return;
    }
    let made_by_kds = |cx: i32, cz: i32| sp.is_none() || shared.world().and_then(|w| w.made_by_kds(cx, cz, &shared.blocks, shared.fallback_block)).unwrap_or(false);
    let reach = if tick_dist <= 4 { 44.0f32 } else { 128.0 };
    let r = ((reach as i32 + 15) >> 4).min(tick_dist);
    let chance = 1.0 - (1.0f32 - 11.0 / 4000.0).powi(10);
    let d2 = |q: &PlayerView, c: [f32; 3]| (0..3).map(|i| (q.feet[i] - c[i]).powi(2)).sum::<f32>();
    let t = tables();
    let Some(&def) = t.by_id.get("minecraft:pillager") else { return };
    for p in players {
        let (pcx, pcz) = ((p.feet[0].floor() as i32) >> 4, (p.feet[2].floor() as i32) >> 4);
        for cx in pcx - r..=pcx + r {
            for cz in pcz - r..=pcz + r {
                // 地形生成の場所は別のスレッドで調べる。くじに当たる前から頼んでおく（当たったときに答えがあるように）
                let old = sp.and_then(|s| s.by_chunk.get(&(cx, cz)));
                let made = if old.is_none() { crate::worldgen::server::OUTPOST_SPOTS.get(cx, cz) } else { None };
                if rng.f32() >= chance {
                    continue;
                }
                let list = match old {
                    Some(l) => l.clone(),
                    None => made.unwrap_or_default(),
                };
                if list.is_empty() || (old.is_none() && !made_by_kds(cx, cz)) {
                    continue;
                }
                let mid = [cx as f32 * 16.0 + 8.0, p.feet[1], cz as f32 * 16.0 + 8.0];
                let mine = d2(p, mid);
                if all.iter().any(|q| q.id != p.id && { let o = d2(q, mid); o < mine || (o == mine && q.id < p.id) }) {
                    continue;
                }
                let [x, z, y0, y1] = list[(rng.next() % list.len() as u64) as usize];
                let Some(y) = find_y(&mut m.terrain, shared, x, z, y0.max(-63), y1.min(318)) else { continue };
                let at = [x as f32, y as f32 + super::spawn::snow_top(&mut m.terrain, shared, [x, y, z]).unwrap_or(0.0), z as f32];
                let near = all.iter().map(|q| d2(q, at)).fold(f32::MAX, f32::min);
                if near < 24.0 * 24.0 || near > reach * reach {
                    continue;
                }
                let monsters = m
                    .list
                    .values()
                    .filter(|mb| mb.dim == 0 && mb.dead.is_none() && mb.def().category == "monster" && {
                        let (mx, mz) = mb.chunk();
                        (mx - cx).abs() <= 4 && (mz - cz).abs() <= 4
                    })
                    .count();
                if monsters >= 17 {
                    continue;
                }
                if crate::script::kevents_dmg::spawn_before(def, at, crate::game::dim::current(), "Natural") {
                    continue;
                }
                let rid = m.spawn(shared, def, at, rng.f32() * 360.0, false);
                if let Some(mb) = m.list.get_mut(&rid) {
                    mb.on_ground = true;
                }
                m.spawn_why[5] += 1;
                if dbg() {
                    eprintln!("モブ: 前哨基地の湧き場所 {:?} に略奪者", [x, y, z]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_file() {
        let o = parse("S 536 2680 184 205\nS 544 2680 184 205\nS 536 2680 184 205\nD 33 167\n# x\nS -2057 1463 128 149\n");
        assert_eq!(o.by_chunk.get(&(33, 167)), Some(&vec![[536, 2680, 184, 205]]));
        assert_eq!(o.by_chunk.get(&(34, 167)), Some(&vec![[544, 2680, 184, 205]]));
        assert_eq!(o.by_chunk.get(&(-129, 91)), Some(&vec![[-2057, 1463, 128, 149]]));
        assert_eq!(o.by_chunk.len(), 3);
    }

    #[test]
    fn spots_like_bds() {
        let o = like_bds(parse("S 551 -2664 184 205\nS -553 7 184 205\nS 567 100 70 88\nS -166948 -226019 63 319\n"));
        assert_eq!(o.by_chunk[&(34, -167)], vec![[552, -2664, 184, 204]]);
        assert_eq!(o.by_chunk[&(-35, 0)], vec![[-553, 8, 184, 204]]);
        assert_eq!(o.by_chunk[&(35, 6)], vec![[567, 100, 70, 74]]);
        assert_eq!(o.by_chunk[&(-10435, -14127)], vec![[-166948, -226019, 63, 319]]);
    }

    /// 本物の表（バニラ）の上で: 床（石）の上の 2×2×2 が空いていればいちばん高い所・足場の上でも湧く・ふさがっていれば湧かない
    #[test]
    fn find_highest_clear_spot() {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        let sh = Shared::new(None, cfg);
        let stone = crate::game::blocks::state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let mut t = Terrain::default();
        for x in -3..=3 {
            for z in -3..=3 {
                for y in 99..=130 {
                    t.memo.insert([x, y, z], if y == 99 || y == 110 { stone } else { sh.air });
                }
            }
        }
        // 床 y=99 と y=110（2 階）: いちばん高い 111 に湧く
        assert_eq!(find_y(&mut t, &sh, 0, 0, 100, 118), Some(111));
        // 2 階の上をふさぐ（2×2 の角のマス -1,112,-1）→ 1 階の 100
        t.memo.insert([-1, 112, -1], stone);
        assert_eq!(find_y(&mut t, &sh, 0, 0, 100, 118), Some(100));
        // 範囲に床が無い
        assert_eq!(find_y(&mut t, &sh, 0, 0, 113, 118), None);
    }
}
