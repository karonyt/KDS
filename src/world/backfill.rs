//! すでにできているチャンクへ、生成ルールの鉱石をあとから足す（12/24）。
//!
//! 12/23 までの KDS は、行動パックの生成ルールを地上だけに当てていて、KDS の作ったネザー・エンドには、そこに出るはずの鉱石が 1 つも無い。
//! 作り直すと建物が消えるので、できている地形はそのままにして、鉱石だけを足す。
//!
//! - 対象: 前の作り方の KDS が作ったネザー・エンドのチャンク。版の記録（0x2c）が 41 で、BDS だけが書く記録（0x3f など）の無い物。
//!   BDS 1.26.70 のチャンクの版は 42。直したあとの KDS も、ネザー・エンドは 42 で書く（version_for）ので、当たらない。
//! - 読み込んだときに 1 回だけ足して、版の記録を 42 にする。ブロックと同じチャンクの記録の中なので、片方だけが保存されることはない。
//!   前の版の本体は、できているチャンクの版の記録に触らない（知らない記録も含めてそのまま書き戻す）ので、戻しても印は残る。
//! - 場所は、新しく作るときと同じ計算（ワールドの種・チャンクの位置・ルールの名前。まわり 3×3 のチャンク）で決まる。
//!   印が消えてもう一度当たっても、同じ所にしか出ない。境目でかたまりが切れない。
//! - 人が手を入れた所には足さない。変えるのは、手つかずの岩の中のネザーラック・エンドストーンだけ（far_from_people）:
//!   まわり 26 マスのどれかが空気・溶岩（掘った跡・通路・部屋・自然の洞窟）なら足さない。まわり 3 マスに、自然の地形でないブロック
//!   （建材・入れ物・松明・水など）があっても足さない。隣のチャンクも見る。掘った跡と自然の洞窟は見分けられないので、どちらにも足さない。
//!   見分けられないのは、人がネザーラック・エンドストーンを 3 マス以上の厚さに積んだ芯だけ。そこには混ざることがあるが、外からは見えず、
//!   ほかのブロック・入れ物は変わらない。
//! - 足すのは、チャンクを人へ送る前・ブロックを読む前（source.rs の cached）。あとから変わって見えることはない。
//! - 止める: server.properties の ore-backfill-nether=false・ore-backfill-end=false（環境変数 KARO_ORE_BACKFILL_NETHER・KARO_ORE_BACKFILL_END）。
//!   次元ごとに止まる。止めている間に読んだチャンクには印も付けない（また動かせば、そこから足す）。

use super::bedrock::{self, ChunkPos};
use super::kwf::{self, Payload};
use crate::data::Blocks;
use crate::worldgen::pack_feature::PackFeat;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// 前の作り方の KDS のチャンクの版（地上は今もこれ）
const OLD: u8 = 41;
/// BDS 1.26.70 のチャンクの版。生成ルールの鉱石まで入った KDS のネザー・エンドも、これで書く
const DONE: u8 = 42;

/// 足した重さ（チャンク・足したマス・人が手を入れた所かもしれないので飛ばしたマス・かかった ns・いちばん長かった ns）
static CHUNKS: AtomicU64 = AtomicU64::new(0);
static CELLS: AtomicU64 = AtomicU64::new(0);
static SKIPS: AtomicU64 = AtomicU64::new(0);
static NS: AtomicU64 = AtomicU64::new(0);
static MAX_NS: AtomicU64 = AtomicU64::new(0);

/// 新しく作るチャンクの版の記録
pub fn version_for(dim: i32) -> u8 {
    if matches!(dim, 1 | 2) {
        DONE
    } else {
        OLD
    }
}

/// その次元で足すか（起動の設定）
fn on(dim: i32) -> bool {
    static V: OnceLock<[bool; 2]> = OnceLock::new();
    let v = V.get_or_init(|| {
        ["KARO_ORE_BACKFILL_NETHER", "KARO_ORE_BACKFILL_END"].map(|k| {
            let v = !std::env::var(k).is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false"));
            if !v {
                eprintln!("鉱石のあと足し: 止めている（{k}）");
            }
            v
        })
    });
    usize::try_from(dim - 1).ok().and_then(|i| v.get(i)).copied().unwrap_or(false)
}

/// 前の作り方の KDS が作ったチャンクか
pub fn made_by_old_kds(c: &kwf::Chunk) -> bool {
    let (mut old, mut biomes) = (false, false);
    for e in &c.entries {
        match (e.tag, &e.payload) {
            (bedrock::TAG_VERSION, Payload::Raw(v)) => old = v.as_slice() == [OLD],
            (bedrock::TAG_DATA3D, _) => biomes = true,
            // BDS だけが書く記録（0x3b 検査の値・0x3c 種・0x3d〜0x40 つなぎ目や中身の要約）。古い BDS のチャンクにも版 41 がある
            (0x3b..=0x40, _) => return false,
            _ => {}
        }
    }
    old && biomes
}

/// KDS が作ったチャンクか（版は問わない）。BDS のチャンクには 0x3b〜0x40 のどれかが必ずある
pub fn made_by_kds(c: &kwf::Chunk) -> bool {
    c.entries.iter().any(|e| e.tag == bedrock::TAG_DATA3D) && !c.entries.iter().any(|e| (0x3b..=0x40).contains(&e.tag))
}

/// 足すチャンクなら、当てる生成ルール
pub fn wanted(dim: i32, c: &kwf::Chunk) -> Option<&'static PackFeat> {
    if !matches!(dim, 1 | 2) || !made_by_old_kds(c) || !on(dim) {
        return None;
    }
    #[cfg(test)]
    if let Some(f) = tests::RULES.with(|r| r.get()) {
        return Some(f);
    }
    crate::worldgen::server::pack_feats(dim)
}

/// 済んだ印
pub fn mark(c: &mut kwf::Chunk) {
    for e in &mut c.entries {
        if e.tag == bedrock::TAG_VERSION {
            e.payload = Payload::Raw(vec![DONE]);
        }
    }
}

/// マスの見分け。表に無いブロックは、人の置いた物とみなす（要塞・砦のブロックも同じ扱いになる）
const MADE: u8 = 0;
/// 空気・溶岩・草など（人が掘った跡かもしれない）
const OPEN: u8 = 1;
/// 自然の岩
const ROCK: u8 = 2;

fn classes(blocks: &Blocks) -> &'static HashMap<u32, u8> {
    static V: OnceLock<HashMap<u32, u8>> = OnceLock::new();
    const ROCKS: &[&str] = &[
        "netherrack", "end_stone", "bedrock", "soul_sand", "soul_soil", "basalt", "blackstone", "gravel", "magma", "quartz_ore", "nether_gold_ore", "ancient_debris", "crimson_nylium",
        "warped_nylium",
    ];
    const OPENS: &[&str] = &[
        "air", "lava", "flowing_lava", "fire", "soul_fire", "brown_mushroom", "red_mushroom", "crimson_roots", "warped_roots", "crimson_fungus", "warped_fungus", "nether_sprouts", "weeping_vines",
        "twisting_vines",
    ];
    V.get_or_init(|| {
        let class = |n: &str| if ROCKS.contains(&n) { ROCK } else if OPENS.contains(&n) { OPEN } else { MADE };
        blocks.states.iter().filter_map(|s| Some((s.network_hash, class(s.name.strip_prefix("minecraft:")?)))).filter(|c| c.1 != MADE).collect()
    })
}

/// 足すときに置き換えてよい岩（ルールの may_replace にほかのブロックがあっても、できている所ではこれだけ）
fn base_rock(dim: i32) -> &'static str {
    if dim == 1 {
        "minecraft:netherrack"
    } else {
        "minecraft:end_stone"
    }
}

/// チャンク 1 つと、その状態表（番号 → ハッシュ）
pub type Loaded = (Arc<kwf::Chunk>, Arc<Vec<u32>>);

/// 見るために開いたチャンク。サブチャンクごとに (記録の番号, ビット数, パレットの見分け)
struct View {
    c: Arc<kwf::Chunk>,
    subs: Vec<Option<(usize, u8, Vec<u8>)>>,
}

impl View {
    fn new((c, rids): Loaded, class: &dyn Fn(u32) -> u8, lo: i32, n: usize) -> View {
        let mut subs: Vec<Option<(usize, u8, Vec<u8>)>> = vec![None; n];
        for (i, e) in c.entries.iter().enumerate() {
            let (Payload::Sub { layers, .. }, Some(y)) = (&e.payload, e.sub) else { continue };
            let Some(s) = usize::try_from(y as i32 - (lo >> 4)).ok().and_then(|y| subs.get_mut(y)) else { continue };
            // 2 層目は水。水はネザーに無く、エンドでも人が置いた物なので、あれば丸ごと人の物とみなす
            let wet = layers.get(1).is_some_and(|l| l.2.iter().any(|&p| rids.get(p as usize).is_none_or(|&r| class(r) != OPEN)));
            let Some((h, _, pal)) = layers.first() else { continue };
            *s = Some((i, h >> 1, pal.iter().map(|&p| if wet { MADE } else { rids.get(p as usize).map_or(MADE, |&r| class(r)) }).collect()));
        }
        View { c, subs }
    }

    /// x・z は 0..16、y は次元の下からの高さ
    fn at(&self, x: usize, y: usize, z: usize) -> u8 {
        let Some(Some((e, bits, class))) = self.subs.get(y >> 4) else { return OPEN };
        let Payload::Sub { layers, .. } = &self.c.entries[*e].payload else { return MADE };
        class.get(super::source::palette_index(*bits, &layers[0].1, (x << 8) | (z << 4) | (y & 15))).copied().unwrap_or(MADE)
    }
}

/// 人の手から離れた岩の中か（このファイルの頭の説明）。at(x, y, z) はマスの見分け（チャンクの外の x・z も）
fn far_from_people(x: i32, y: i32, z: i32, at: &mut dyn FnMut(i32, i32, i32) -> u8) -> bool {
    const R: i32 = 3;
    // 近い所から見る（ほとんどは 1 マス隣で決まる）
    for r in 1..=R {
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                        continue;
                    }
                    let k = at(x + dx, y + dy, z + dz);
                    if k == MADE || (r == 1 && k != ROCK) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// Data3D（高さ 512 バイトのあと、下からサブチャンクごとのバイオーム）を 1 マスずつ引く
struct Biomes<'a> {
    d: &'a [u8],
    /// (ビット数, 詰めた番号の始まり, パレットの始まり, パレットの数)
    secs: Vec<(usize, usize, usize, usize)>,
}

impl<'a> Biomes<'a> {
    fn new(d: &'a [u8]) -> Self {
        let mut secs: Vec<(usize, usize, usize, usize)> = vec![];
        let mut i = 512;
        while i < d.len() {
            let bits = (d[i] >> 1) as usize;
            i += 1;
            if bits == 0x7f {
                // 1 つ下と同じ
                let Some(&s) = secs.last() else { break };
                secs.push(s);
                continue;
            }
            let words = i;
            i += bedrock::word_count(bits as u8) * 4;
            let n = if bits == 0 {
                1
            } else {
                let Some(b) = d.get(i..i + 4) else { break };
                i += 4;
                u32::from_le_bytes(b.try_into().unwrap()) as usize
            };
            if n == 0 || n > 4096 || i + n * 4 > d.len() {
                break;
            }
            secs.push((bits, words, i, n));
            i += n * 4;
        }
        Biomes { d, secs }
    }

    fn u32_at(&self, i: usize) -> u32 {
        self.d.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0)
    }

    /// y は次元の下からの高さ
    fn at(&self, x: usize, y: usize, z: usize) -> Option<u32> {
        let &(bits, words, pal, n) = self.secs.get(y >> 4).or(self.secs.last())?;
        let k = if bits == 0 {
            0
        } else {
            let per = 32 / bits;
            let i = (x << 8) | (z << 4) | (y & 15);
            ((self.u32_at(words + i / per * 4) >> (i % per * bits)) & ((1u32 << bits) - 1)) as usize
        };
        (k < n).then(|| self.u32_at(pal + k * 4))
    }
}

/// 足すマス（サブチャンクの y・その中の番号・置くブロック）。near はまわりのチャンクを見る（まだ無ければ None、あるのに読めなければ Err）
pub fn ores(f: &PackFeat, pos: ChunkPos, (c, rids): Loaded, air: u32, blocks: &Blocks, near: &mut dyn FnMut(ChunkPos) -> std::io::Result<Option<Loaded>>) -> Vec<(i8, usize, u32)> {
    let (lo, hi) = super::terrain_gen::y_range(pos.dim);
    let n = ((hi - lo) / 16) as usize;
    let mut subs: Vec<Option<&(u8, Vec<u32>, Vec<u32>)>> = vec![None; n];
    let mut data3d: &[u8] = &[];
    for e in &c.entries {
        match (&e.payload, e.sub) {
            (Payload::Sub { layers, .. }, Some(y)) => {
                if let Some(s) = usize::try_from(y as i32 - (lo >> 4)).ok().and_then(|y| subs.get_mut(y)) {
                    *s = layers.first();
                }
            }
            (Payload::Raw(v), None) if e.tag == bedrock::TAG_DATA3D => data3d = v,
            _ => {}
        }
    }
    let bio = Biomes::new(data3d);
    let here = |x: usize, y: i32, z: usize| -> Option<u32> {
        let s = subs.get(usize::try_from(y - lo).ok()? >> 4)?;
        let Some((h, words, pal)) = s else { return Some(air) };
        let i = (x << 8) | (z << 4) | (y & 15) as usize;
        pal.get(super::source::palette_index(h >> 1, words, i)).and_then(|&s| rids.get(s as usize)).copied()
    };
    let rock = blocks.default_of(base_rock(pos.dim)).map(|b| b.network_hash);
    let cur = |x: usize, y: i32, z: usize| here(x, y, z).filter(|b| Some(*b) == rock);
    let biome = |x: usize, y: i32, z: usize| bio.at(x, (y - lo).clamp(0, hi - lo - 1) as usize, z).unwrap_or(super::terrain_gen::default_biome(pos.dim));
    let mut out = f.ores_at(pos.x, pos.z, &biome, &cur);
    if out.is_empty() {
        return vec![];
    }
    // まわりのチャンクは、要るときだけ開く。None はまだ見ていない・Some(None) は無い（人も入っていない）・読めない所は Err
    let (natural, own) = (classes(blocks), f.ore_blocks());
    let class = |r: u32| natural.get(&r).copied().unwrap_or(if own.contains(&r) { ROCK } else { MADE });
    let mut grid: [Option<Result<Option<View>, ()>>; 9] = Default::default();
    grid[4] = Some(Ok(Some(View::new((c.clone(), rids.clone()), &class, lo, n))));
    let mut at = |x: i32, y: i32, z: i32| -> u8 {
        if !(lo..hi).contains(&y) {
            return ROCK;
        }
        let (cx, cz) = (x >> 4, z >> 4);
        let g = grid[((cx + 1) * 3 + cz + 1) as usize].get_or_insert_with(|| match near(ChunkPos { x: pos.x + cx, z: pos.z + cz, dim: pos.dim }) {
            Ok(l) => Ok(l.map(|l| View::new(l, &class, lo, n))),
            Err(_) => Err(()),
        });
        match g {
            Ok(Some(v)) => v.at((x & 15) as usize, (y - lo) as usize, (z & 15) as usize),
            Ok(None) => ROCK,
            Err(()) => MADE,
        }
    };
    let all = out.len();
    out.retain(|&(x, y, z, _)| far_from_people(x as i32, y, z as i32, &mut at));
    SKIPS.fetch_add((all - out.len()) as u64, Ordering::Relaxed);
    out.into_iter().map(|(x, y, z, b)| ((y >> 4) as i8, (x << 8) | (z << 4) | (y & 15) as usize, b)).collect()
}

/// 1 チャンクに足し終わった
pub fn note(cells: usize, t: std::time::Instant) {
    let ns = t.elapsed().as_nanos() as u64;
    CHUNKS.fetch_add(1, Ordering::Relaxed);
    CELLS.fetch_add(cells as u64, Ordering::Relaxed);
    NS.fetch_add(ns, Ordering::Relaxed);
    MAX_NS.fetch_max(ns, Ordering::Relaxed);
}

/// 前に取り出してから足した [チャンクの数, 足したマス, 飛ばしたマス, 合計 ns, いちばん長かった ns]
pub fn take_stats() -> [u64; 5] {
    [&CHUNKS, &CELLS, &SKIPS, &NS, &MAX_NS].map(|a| a.swap(0, Ordering::Relaxed))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::world::source::KwfWorld;
    use crate::worldgen::server::{to_parts, vanilla, Server};
    use std::collections::HashSet;

    thread_local! {
        /// 試験: この thread で当てる生成ルール（本物の地形生成は始めない）
        pub static RULES: std::cell::Cell<Option<&'static PackFeat>> = const { std::cell::Cell::new(None) };
    }

    fn def(tag: &str, from: &str, to: &str) -> crate::game::bp::feature::Def {
        (
            format!("test:{tag}_rule"),
            serde_json::json!({
                "conditions": {"placement_pass": "underground_pass", "minecraft:biome_filter": [{"test": "has_biome_tag", "operator": "==", "value": tag}]},
                "distribution": {"iterations": 6, "x": {"distribution": "uniform", "extent": [0, 16]}, "y": {"distribution": "uniform", "extent": [5, 60]}, "z": {"distribution": "uniform", "extent": [0, 16]}}
            }),
            "minecraft:ore_feature".to_string(),
            serde_json::json!({"count": 9, "replace_rules": [{"places_block": to, "may_replace": [from]}]}),
        )
    }

    /// ワールドの中の、そのブロックの位置を全部
    fn find(w: &KwfWorld, rid: u32, n: i32, blocks: &Blocks, air: u32) -> Vec<[i32; 3]> {
        let set = HashSet::from([rid]);
        let mut v: Vec<[i32; 3]> = (0..n).flat_map(|cx| (0..n).flat_map(move |cz| [(cx, cz)])).flat_map(|(cx, cz)| w.find_block_positions(cx, cz, &set, blocks, air)).collect();
        v.sort_unstable();
        v
    }

    /// 人の手から離れた岩だけ: 空気・溶岩は 26 方向の隣まで、置いた物は 3 マスまで
    #[test]
    fn keeps_away_from_holes_and_builds() {
        let far = |p: [i32; 3], k: u8| far_from_people(0, 50, 0, &mut |x, y, z| if [x, y - 50, z] == p { k } else { ROCK });
        assert!(far([0, 0, 1], ROCK) && far([4, 0, 0], MADE) && far([0, -4, 0], MADE) && far([0, 2, 0], OPEN));
        for p in [[1, 0, 0], [0, -1, 0], [1, 1, 1], [-1, 0, 1]] {
            assert!(!far(p, OPEN) && !far(p, MADE), "{p:?}");
        }
        for p in [[3, 0, 0], [0, 3, 0], [-3, -3, 3], [2, 0, -1]] {
            assert!(!far(p, MADE), "{p:?}");
        }
    }

    /// 前の作り方のネザーに 1 回だけ足す: 新しく作るときと同じ場所・人が手を入れた所のそばは飛ばす・読み直しても増えない・
    /// 掘った跡には戻らない・BDS のチャンクと新しいチャンクには触らない
    #[test]
    fn adds_once_at_the_same_places() {
        let blocks = Blocks::load();
        let hash = |n: &str| blocks.default_of(n).unwrap().network_hash;
        let (air, rack, ore, chest) = (hash("minecraft:air"), hash("minecraft:netherrack"), hash("minecraft:lapis_block"), hash("minecraft:chest"));
        const N: i32 = 5;
        let s = vanilla(12345, 1, &blocks, air, air, 1);
        let Server::Vanilla { shared, biome_ids, .. } = &s else { panic!() };
        let rules: &'static PackFeat = Box::leak(Box::new(PackFeat::from_defs(&[def("nether", "netherrack", "lapis_block")], 12345, &blocks, air, Some(biome_ids)).unwrap()));
        let root = std::env::temp_dir().join(format!("kds-backfill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("kwf.json"), "{}").unwrap();
        let open = || KwfWorld::open(&root, &blocks).unwrap().in_dim(1);
        let ver = |w: &KwfWorld, x: i32, z: i32| w.chunk_record(ChunkPos { x, z, dim: 1 }, bedrock::TAG_VERSION, &blocks, air).unwrap();
        // 前の作り方のチャンク（版 41・鉱石なし）を作って保存する。(0, 0) は新しい作り方の印、(1, 0) は BDS の記録を付ける
        let w = open();
        let mut places: Vec<[i32; 3]> = vec![];
        for cx in 0..N {
            for cz in 0..N {
                let g = shared.generate(cx, cz);
                let (subs, d3) = to_parts(&s, &g);
                let pos = ChunkPos { x: cx, z: cz, dim: 1 };
                if cx > 1 || cz > 0 {
                    // 新しく作るときの計算で置かれる場所
                    let mut with = subs.clone();
                    rules.apply(&g, &mut with, &|x, z, y| biome_ids[g.biomes[(x * 16 + z) * g.height as usize + y] as usize], &|_, _, _| false);
                    for (a, b) in with.iter().zip(&subs) {
                        for i in (0..4096).filter(|&i| a.1[i] != b.1[i]) {
                            places.push([cx * 16 + (i >> 8) as i32, a.0 as i32 * 16 + (i & 15) as i32, cz * 16 + (i >> 4 & 15) as i32]);
                        }
                    }
                }
                assert!(w.install_generated(pos, subs, d3, &blocks, air));
                assert_eq!(ver(&w, cx, cz), [DONE], "新しく作るチャンクの版");
                if (cx, cz) != (0, 0) {
                    w.set_chunk_record(pos, bedrock::TAG_VERSION, Some(vec![OLD]), &blocks, air);
                }
            }
        }
        w.set_chunk_record(ChunkPos { x: 1, z: 0, dim: 1 }, 0x3f, Some(vec![1; 8]), &blocks, air);
        w.save().unwrap();
        // 足してよい場所を、ブロックを 1 つずつ引いて数える（ores とは別の数え方）。止めている間（ルールなし）は何も変わらず、印も付かない
        let far = |w: &KwfWorld, p: &[i32; 3]| {
            (-3..=3).all(|dx: i32| {
                (-3..=3).all(|dy: i32| {
                    (-3..=3).all(|dz: i32| {
                        let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                        // 5×5 の外はまだ無いチャンク
                        if !(0..N * 16).contains(&q[0]) || !(0..N * 16).contains(&q[2]) {
                            return true;
                        }
                        let b = w.block_at(q, &blocks, air, air).unwrap();
                        let k = classes(&blocks).get(&b).copied().unwrap_or(MADE);
                        k == ROCK || (k == OPEN && dx.abs().max(dy.abs()).max(dz.abs()) > 1)
                    })
                })
            })
        };
        places.sort_unstable();
        let w = open();
        assert!(find(&w, ore, N, &blocks, air).is_empty());
        let clean: Vec<[i32; 3]> = places.iter().copied().filter(|p| far(&w, p)).collect();
        assert_eq!((ver(&w, 2, 2), w.dirty()), (vec![OLD], 0));
        assert!(clean.len() > 100 && clean.len() < places.len(), "{} / {}", clean.len(), places.len());
        // 人の手: 1 つの場所の 3 マス上にチェスト。チャンクの端の 1 つは、隣のチャンクの側を掘る（斜め）
        let a = clean[clean.len() / 2];
        let b = *clean.iter().find(|p| p[0] & 15 == 15 && (0..3).any(|k| (p[k] - a[k]).abs() > 12) && p[0] < N * 16 - 1).unwrap();
        w.set_block([a[0], a[1] + 3, a[2]], chest, &blocks, air, air);
        w.set_block([b[0] + 1, b[1] + 1, b[2]], air, &blocks, air, air);
        w.save().unwrap();
        let want: Vec<[i32; 3]> = clean.iter().copied().filter(|p| far(&w, p)).collect();
        assert!(!want.contains(&a) && !want.contains(&b) && want.len() > 90);
        // 読み込むと足す
        RULES.with(|r| r.set(Some(rules)));
        let w = open();
        let got = find(&w, ore, N, &blocks, air);
        assert_eq!(got, want);
        assert_eq!((ver(&w, 0, 0), ver(&w, 1, 0), ver(&w, 2, 2)), (vec![DONE], vec![OLD], vec![DONE]));
        assert!(!got.iter().any(|p| p[0] < 32 && p[2] < 16), "新しいチャンク・BDS のチャンクに足した");
        // 送る中身にも入っている（読み込んですぐ送る道）
        let w2 = open();
        let mut shown = 0;
        for cx in 0..N {
            for cz in 0..N {
                let (c, rids) = w2.raw_chunk(ChunkPos { x: cx, z: cz, dim: 1 }, &blocks, air).unwrap().unwrap();
                for e in &c.entries {
                    if let Payload::Sub { layers, .. } = &e.payload {
                        let (h, words, pal) = &layers[0];
                        shown += (0..4096).filter(|&i| rids[pal[crate::world::source::palette_index(h >> 1, words, i)] as usize] == ore).count();
                    }
                }
            }
        }
        assert_eq!(shown, got.len());
        // 1 つ掘り、1 つはネザーラックに戻してから保存 → 開き直しても、その 2 つは戻らず、ほかは同じ
        let (dug, put) = (got[0], got[got.len() - 1]);
        w.set_block(dug, air, &blocks, air, air);
        w.set_block(put, rack, &blocks, air, air);
        w.save().unwrap();
        assert_eq!(w.dirty(), 0);
        let w = open();
        let left: Vec<[i32; 3]> = got.iter().copied().filter(|p| *p != dug && *p != put).collect();
        assert_eq!(find(&w, ore, N, &blocks, air), left);
        assert_eq!(w.dirty(), 0, "2 回目は書き直さない");
        // 印だけが消えても（ほかの道具が書き直したなど）、同じ場所にしか出ない
        for cx in 0..N {
            for cz in 0..N {
                w.set_chunk_record(ChunkPos { x: cx, z: cz, dim: 1 }, bedrock::TAG_VERSION, Some(vec![OLD]), &blocks, air);
            }
        }
        w.save().unwrap();
        let w = open();
        let again: Vec<[i32; 3]> = find(&w, ore, N, &blocks, air).into_iter().filter(|p| p[0] >= 16 || p[2] >= 16).collect();
        let back: Vec<[i32; 3]> = got.iter().copied().filter(|p| *p != dug).collect();
        assert_eq!(again, back, "掘って空気になった所以外は、同じ場所");
        RULES.with(|r| r.set(None));
        let _ = std::fs::remove_dir_all(&root);
    }
}
