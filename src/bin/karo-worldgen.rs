//! karo-worldgen: 地形生成の試験と、BDS で作った地形との比べ。
//!   karo-worldgen gen <種> <cx> <cz> [n]          n×n チャンクを作り、時間とメモリと中身の数を出す
//!   karo-worldgen blocks <名前の一部>              統合版のブロックの状態の一覧（名前を確かめる）
//!   karo-worldgen blocks <番号>...                 ネットワークの番号（UpdateBlock に出る数）から名前と状態を引く
//!   karo-worldgen bds <db> [最大チャンク数]         BDS のワールドの数（高さ・バイオーム・鉱石・洞窟）
//!   karo-worldgen compare <種> <db> [最大チャンク数] BDS の仕上がったチャンクと同じ所を作って比べる
//!   karo-worldgen map <種> <cx> <cz> <n> <out.ppm>  上から見た地図（バイオームの色と高さ）
//!   karo-worldgen jigover <種> cx0 cz0 cx1 cz1 [刻み] [名前]  構造物の部品の箱どうしの重なり（含むものは除く）
//!   karo-worldgen boxdump <種|bds:db> x0 y0 z0 x1 y1 z1   箱の中のブロック（空気・水以外）を 1 行ずつ（構造物の突き合わせ）
//!   karo-worldgen findbiome <種> <バイオーム> [半径] [刻み] そのバイオームのあるチャンクを探す（洞窟のバイオームも）
//!   karo-worldgen packores <種> <ワールド> <出す先> <範囲>...  行動パックの鉱石の数（本体と同じ道で作る）と、生成ルールにかかる時間
//!   karo-worldgen sendtime <KWF のワールド> <チャンクの数>  チャンク 1 つを人へ送る形にする時間（WG_XRAY=0・vanilla・all で、隠す鉱石を変えて比べる）
//!   karo-worldgen backfill <KWF のワールドの写し>  できているチャンクへ鉱石をあとから足して（world/backfill.rs）、変わった所を全部調べる（写しは書き換わる）

use karo_server::world::bedrock::{self, ChunkPos};
use karo_server::world::leveldb::{DbFilter, DbIter};
use karo_server::worldgen::{self, bedrock as wb};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

fn rss_kb() -> u64 {
    karo_server::os::proc_status_kb("VmHWM:")
}

/// 統合版のチャンク 1 つ（比べるため: 名前の表と、柱ごとの並び）
struct BChunk {
    names: Vec<String>,
    /// (x*16+z)*384 + (y+64) → names の番号
    col: Vec<u16>,
    /// Data3D のバイオーム（同じ並び）。無ければ空
    biomes: Vec<u32>,
}

fn is_terrain(n: &str) -> bool {
    let n = n.trim_start_matches("minecraft:");
    if n == "air" || n.contains("water") || n.contains("lava") {
        return false;
    }
    const NOT: [&str; 30] = [
        "leaves", "log", "wood", "short_grass", "tall_grass", "fern", "flower", "bush", "vine", "snow_layer", "kelp", "seagrass", "coral", "mushroom", "cactus", "reeds", "sapling",
        "dandelion", "poppy", "tulip", "orchid", "allium", "bluet", "daisy", "lily", "petals", "litter", "sugar", "pumpkin", "melon",
    ];
    !NOT.iter().any(|k| n.contains(k))
}

#[derive(Default)]
struct Stats {
    chunks: u64,
    heights: BTreeMap<i32, u64>,
    surface_biome: BTreeMap<String, u64>,
    blocks: HashMap<String, u64>,
    /// 地表より下（y < 高さ-8）の空気の数と全体
    under_air: u64,
    under_all: u64,
    ores_by_y: BTreeMap<(String, i32), u64>,
    top_block: HashMap<String, u64>,
}

impl Stats {
    fn add(&mut self, c: &BChunk, biome_name: &dyn Fn(u32) -> String) {
        self.chunks += 1;
        let mut ids: Vec<u64> = vec![0; c.names.len()];
        for x in 0..16 {
            for z in 0..16 {
                let base = (x * 16 + z) * 384;
                let mut h = -65;
                for yi in (0..384).rev() {
                    if is_terrain(&c.names[c.col[base + yi] as usize]) {
                        h = yi as i32 - 64;
                        break;
                    }
                }
                *self.heights.entry(h).or_default() += 1;
                if h > -65 {
                    *self.top_block.entry(c.names[c.col[base + (h + 64) as usize] as usize].clone()).or_default() += 1;
                    if !c.biomes.is_empty() {
                        *self.surface_biome.entry(biome_name(c.biomes[base + (h + 64) as usize])).or_default() += 1;
                    }
                }
                for yi in 0..384 {
                    let b = c.col[base + yi] as usize;
                    ids[b] += 1;
                    let y = yi as i32 - 64;
                    if y < h - 8 {
                        self.under_all += 1;
                        let n = &c.names[b];
                        if n.ends_with(":air") || n.ends_with("cave_air") {
                            self.under_air += 1;
                        }
                    }
                    let n = &c.names[b];
                    if n.ends_with("_ore") {
                        *self.ores_by_y.entry((n.trim_start_matches("minecraft:").to_string(), y.div_euclid(16) * 16)).or_default() += 1;
                    }
                }
            }
        }
        for (i, n) in ids.into_iter().enumerate() {
            if n > 0 {
                *self.blocks.entry(c.names[i].trim_start_matches("minecraft:").to_string()).or_default() += n;
            }
        }
    }

    fn print(&self, label: &str) {
        let cols: u64 = self.heights.values().sum();
        let mean = self.heights.iter().map(|(h, n)| *h as f64 * *n as f64).sum::<f64>() / cols.max(1) as f64;
        println!("== {label}: チャンク {}・柱 {cols}", self.chunks);
        println!("高さ: 平均 {mean:.1}");
        let mut buckets: BTreeMap<i32, u64> = BTreeMap::new();
        for (h, n) in &self.heights {
            *buckets.entry(h.div_euclid(16) * 16).or_default() += n;
        }
        println!("  高さの分布(16ごと): {}", buckets.iter().map(|(h, n)| format!("{h}:{:.1}%", *n as f64 * 100.0 / cols as f64)).collect::<Vec<_>>().join(" "));
        let mut b: Vec<_> = self.surface_biome.iter().collect();
        b.sort_by(|a, b| b.1.cmp(a.1));
        println!("  地表のバイオーム: {}", b.iter().take(30).map(|(k, n)| format!("{k}:{:.1}%", **n as f64 * 100.0 / cols as f64)).collect::<Vec<_>>().join(" "));
        let mut t: Vec<_> = self.top_block.iter().collect();
        t.sort_by(|a, b| b.1.cmp(a.1));
        println!("  いちばん上: {}", t.iter().take(16).map(|(k, n)| format!("{}:{:.1}%", k.trim_start_matches("minecraft:"), **n as f64 * 100.0 / cols as f64)).collect::<Vec<_>>().join(" "));
        println!("  地下(地表-8 より下)の空気: {:.2}%", self.under_air as f64 * 100.0 / self.under_all.max(1) as f64);
        let mut bl: Vec<_> = self.blocks.iter().collect();
        bl.sort_by(|a, b| b.1.cmp(a.1));
        let per = |n: u64| n as f64 / self.chunks.max(1) as f64;
        println!("  ブロック(1 チャンクあたり): {}", bl.iter().take(45).map(|(k, n)| format!("{k}:{:.1}", per(**n))).collect::<Vec<_>>().join(" "));
        let mut ores: BTreeMap<&str, u64> = BTreeMap::new();
        for ((n, _), c) in &self.ores_by_y {
            *ores.entry(n.as_str()).or_default() += c;
        }
        for (o, total) in &ores {
            let by: Vec<String> = self.ores_by_y.iter().filter(|((n, _), _)| n == o).map(|((_, y), c)| format!("{y}:{:.1}", per(*c))).collect();
            println!("  鉱石 {o} {:.1}/チャンク  y別: {}", per(*total), by.join(" "));
        }
    }
}

fn read_bds(db: &std::path::Path, max: usize, finalized_only: bool) -> BTreeMap<(i32, i32), BChunk> {
    let mut raw: BTreeMap<(i32, i32), (HashMap<i8, Vec<u8>>, Option<Vec<u8>>, Option<i32>)> = BTreeMap::new();
    for r in DbIter::open(db, DbFilter { file: None }).expect("db") {
        let r = r.expect("rec");
        let Some(k) = bedrock::parse_chunk_key(&r.key) else { continue };
        if k.pos.dim != dimk() {
            continue;
        }
        let e = raw.entry((k.pos.x, k.pos.z)).or_default();
        match k.tag {
            bedrock::TAG_SUBCHUNK => {
                e.0.insert(k.sub.unwrap_or(0), r.value);
            }
            bedrock::TAG_DATA3D => e.1 = Some(r.value),
            0x36 => e.2 = Some(i32::from_le_bytes(r.value[..4].try_into().unwrap_or([0; 4]))),
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    for ((x, z), (subs, d3, fin)) in raw {
        if finalized_only && fin != Some(2) {
            continue;
        }
        if out.len() >= max {
            break;
        }
        let mut names: Vec<String> = vec!["minecraft:air".into()];
        let mut col = vec![0u16; 256 * 384];
        for (sy, v) in subs {
            let Some(s) = bedrock::decode_subchunk(&v) else { continue };
            let Some(l) = s.layers.first() else { continue };
            let pal: Vec<u16> = l
                .palette
                .iter()
                .map(|p| {
                    let c = karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(p), karo_server::proto::nbt::Enc::LittleEndian).ok();
                    let n = c.as_ref().and_then(|c| c.str("name").map(String::from)).unwrap_or_default();
                    match names.iter().position(|x| *x == n) {
                        Some(i) => i as u16,
                        None => {
                            names.push(n);
                            (names.len() - 1) as u16
                        }
                    }
                })
                .collect();
            let bits = l.bits();
            for idx in 0..4096usize {
                let pi = if bits == 0 {
                    0
                } else {
                    let per = 32 / bits as usize;
                    ((l.words[idx / per] >> ((idx % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize
                };
                let (lx, lz, ly) = (idx >> 8, (idx >> 4) & 15, idx & 15);
                let y = sy as i32 * 16 + ly as i32;
                if !(-64..320).contains(&y) {
                    continue;
                }
                col[(lx * 16 + lz) * 384 + (y + 64) as usize] = pal.get(pi).copied().unwrap_or(0);
            }
        }
        let biomes = d3.map(|d| parse_data3d(&d)).unwrap_or_default();
        out.insert((x, z), BChunk { names, col, biomes });
    }
    if let (Some(a), Some(b)) = (out.keys().next(), out.keys().next_back()) {
        let zs: Vec<i32> = out.keys().map(|k: &(i32, i32)| k.1).collect();
        eprintln!("BDS のチャンクの場所: x {}〜{}・z {}〜{}", a.0, b.0, zs.iter().min().unwrap(), zs.iter().max().unwrap());
    }
    out
}

/// Data3D → 柱ごとのバイオーム（(x*16+z)*384 + y+64）
fn parse_data3d(d: &[u8]) -> Vec<u32> {
    let mut out = vec![0u32; 256 * 384];
    let mut i = 512;
    let mut last: Option<(u8, Vec<u32>, Vec<u32>)> = None;
    for sub in 0..24 {
        if i >= d.len() {
            break;
        }
        let h = d[i];
        i += 1;
        let bits = h >> 1;
        let (bits, words, pal) = if bits == 0x7f {
            match &last {
                Some(l) => l.clone(),
                None => break,
            }
        } else {
            let wc = bedrock::word_count(bits);
            let words: Vec<u32> = (0..wc).map(|k| u32::from_le_bytes(d[i + k * 4..i + k * 4 + 4].try_into().unwrap())).collect();
            i += wc * 4;
            let n = if bits == 0 {
                1
            } else {
                let n = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
                i += 4;
                n
            };
            let pal: Vec<u32> = (0..n).map(|k| u32::from_le_bytes(d[i + k * 4..i + k * 4 + 4].try_into().unwrap())).collect();
            i += n * 4;
            (bits, words, pal)
        };
        for idx in 0..4096usize {
            let pi = if bits == 0 {
                0
            } else {
                let per = 32 / bits as usize;
                ((words[idx / per] >> ((idx % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize
            };
            let (lx, lz, ly) = (idx >> 8, (idx >> 4) & 15, idx & 15);
            let at = (lx * 16 + lz) * 384 + sub * 16 + ly + if dimk() == 0 { 0 } else { 64 };
            if at < out.len() && sub * 16 + ly + if dimk() == 0 { 0 } else { 64 } < 384 {
                out[at] = pal.get(pi).copied().unwrap_or(0);
            }
        }
        last = Some((bits, words, pal));
    }
    out
}

fn bedrock_biome_names() -> HashMap<u32, String> {
    let raw: &[u8] = include_bytes!("../../data/vanilla/1.26.66/biomes.json");
    let v: serde_json::Value = serde_json::from_slice(raw).unwrap();
    v.as_object().unwrap().iter().map(|(k, v)| (v[0].as_u64().unwrap() as u32, k.clone())).collect()
}

/// 作ったチャンクを比べる形に
/// KARO_DIM（0 地上・1 ネザー・2 エンド）
fn dimk() -> i32 {
    std::env::var("KARO_DIM").ok().and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn to_bchunk(ow: &worldgen::Overworld, g: &worldgen::Generated) -> BChunk {
    let mut names: Vec<String> = vec![];
    let mut map: HashMap<u16, u16> = HashMap::new();
    let h = g.height as usize;
    // 生成の柱（min_y から h 個）を、-64〜320 の 384 個の柱に置く（外は空気）
    let at = |i: usize| -> usize { (i / h) * 384 + (g.min_y + 64) as usize + i % h };
    if h != 384 {
        map.insert(worldgen::blocks::AIR, 0);
        names.push("minecraft:air".into());
    }
    let mut col = vec![0u16; 256 * 384];
    for (i, &b) in g.blocks.iter().enumerate() {
        let id = *map.entry(b).or_insert_with(|| {
            names.push(wb::to_bedrock(ow.reg.get(b)).0);
            (names.len() - 1) as u16
        });
        col[at(i)] = id;
    }
    let ids = wb::biome_ids(&ow.dim.biomes);
    let mut biomes = vec![0u32; 256 * 384];
    for (i, b) in g.biomes.iter().enumerate() {
        biomes[at(i)] = ids[*b as usize];
    }
    BChunk { names, col, biomes }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("");
    match cmd {
        "mem" => {
            // メモリの測定: mem <種>（地上の用意・型・チャンク 1 つのあとの RSS と山）
            let st = || {
                let f = |k: &str| karo_server::os::proc_status_kb(k) / 1024;
                format!("RSS {}MB・山 {}MB", f("VmRSS:"), f("VmHWM:"))
            };
            println!("始め: {}", st());
            let t = worldgen::template::all();
            println!("型 {} 個のあと: {}", t.len(), st());
            let seed: i64 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(12345);
            let ow = worldgen::Overworld::new(seed);
            println!("地上の用意のあと: {}", st());
            let mut cache = worldgen::pool::ProtoCache::new(48);
            let _ = worldgen::pool::generate(&ow, &mut cache, 0, 0);
            println!("チャンク 1 つのあと: {}", st());
        }
        // rid <番号>...: 通信用のブロック番号（ハッシュ）から名前と状態を出す（BDS の UpdateBlock を読むとき）
        "dump" => {
            // dump <KWF ワールド> x0 y0 z0 x1 y1 z1: 空気でないブロックを 1 行ずつ（名前と状態）
            let blocks = karo_server::data::Blocks::load();
            let air = blocks.default_of("minecraft:air").map(|b| b.network_hash).unwrap_or(0);
            let w = karo_server::world::source::KwfWorld::open(std::path::Path::new(&a[2]), &blocks).expect("world").in_dim(dimk());
            let v: Vec<i32> = a[3..9].iter().map(|x| x.parse().unwrap()).collect();
            for y in v[1]..=v[4] {
                for z in v[2]..=v[5] {
                    for x in v[0]..=v[3] {
                        let Some((r0, r1)) = w.layers_at([x, y, z], &blocks, air, 0) else { continue };
                        if r0 == air && (r1 == air || r1 == 0) { continue; }
                        let d = |h: u32| blocks.by_hash(h).map(|s| format!("{} {:?}", s.name.trim_start_matches("minecraft:"), s.states.0)).unwrap_or(format!("?{h}"));
                        let l1 = if r1 != air && r1 != 0 { format!(" | {}", d(r1)) } else { String::new() };
                        println!("{x} {y} {z} {}{l1} #{r0}", d(r0));
                    }
                }
            }
        }
        "bdsdump" => {
            // bdsdump <BDS の db> x0 y0 z0 x1 y1 z1: BDS のワールドから箱の中の空気でないブロック（dump と同じ形）
            let blocks = karo_server::data::Blocks::load();
            let v: Vec<i32> = a[3..9].iter().map(|x| x.parse().unwrap()).collect();
            let (cx0, cx1, cz0, cz1) = (v[0] >> 4, v[3] >> 4, v[2] >> 4, v[5] >> 4);
            let inr = |k: &[u8]| -> bool {
                if k.len() < 8 { return false; }
                let x = i32::from_le_bytes(k[0..4].try_into().unwrap());
                let z = i32::from_le_bytes(k[4..8].try_into().unwrap());
                (cx0..=cx1).contains(&x) && (cz0..=cz1).contains(&z)
            };
            let mut pre: Vec<Vec<u8>> = vec![];
            for cx in cx0..=cx1 { for cz in cz0..=cz1 { let mut b = cx.to_le_bytes().to_vec(); b.extend_from_slice(&cz.to_le_bytes()); pre.push(b); } }
            let filt = DbFilter { file: Some(Box::new(move |sm: &[u8], lg: &[u8]| {
                let cut = |k: &[u8]| k[..k.len().min(8)].to_vec();
                pre.iter().any(|p| cut(sm).as_slice() <= p.as_slice() && p.as_slice() <= cut(lg).as_slice())
            })) };
            let mut out: Vec<([i32; 3], String, u32)> = vec![];
            for r in DbIter::open(std::path::Path::new(&a[2]), filt).expect("db") {
                let r = r.expect("rec");
                if !inr(&r.key) { continue; }
                let Some(k) = bedrock::parse_chunk_key(&r.key) else { continue };
                if k.pos.dim != 0 || k.tag != bedrock::TAG_SUBCHUNK { continue; }
                let Some(sy) = k.sub else { continue };
                let Some(s) = bedrock::decode_subchunk(&r.value) else { continue };
                let Some(l) = s.layers.first() else { continue };
                let pal: Vec<(String, u32)> = l.palette.iter().map(|p| {
                    let c = karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(p), karo_server::proto::nbt::Enc::LittleEndian).ok();
                    let Some(c) = c else { return ("?".into(), 0) };
                    let n = c.str("name").unwrap_or("?").to_string();
                    let st = match c.get("states") { Some(karo_server::proto::nbt::Value::Compound(x)) => x.clone(), _ => Default::default() };
                    let ver = c.get("version").and_then(|v| if let karo_server::proto::nbt::Value::Int(i) = v { Some(*i) } else { None }).unwrap_or(0);
                    let h = blocks.resolve(&n, &st, ver).map(|b| b.network_hash).unwrap_or(0);
                    (n, h)
                }).collect();
                let bits = l.bits();
                for i in 0..4096usize {
                    let pi = if bits == 0 { 0 } else { let per = 32 / bits as usize; ((l.words[i / per] >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize };
                    let (lx, ly, lz) = ((i >> 8) as i32, (i & 15) as i32, ((i >> 4) & 15) as i32);
                    let p = [k.pos.x * 16 + lx, sy as i32 * 16 + ly, k.pos.z * 16 + lz];
                    if p[0] < v[0] || p[0] > v[3] || p[1] < v[1] || p[1] > v[4] || p[2] < v[2] || p[2] > v[5] { continue; }
                    let (n, h) = &pal[pi.min(pal.len() - 1)];
                    if n == "minecraft:air" { continue; }
                    out.push((p, n.clone(), *h));
                }
            }
            out.sort_by_key(|(p, _, _)| (p[1], p[2], p[0]));
            for (p, n, h) in out {
                let d = blocks.by_hash(h).map(|s| format!("{} {:?}", s.name.trim_start_matches("minecraft:"), s.states.0)).unwrap_or(format!("{n} ?"));
                println!("{} {} {} {d} #{h}", p[0], p[1], p[2]);
            }
        }
        "rid" => {
            let b = karo_server::data::Blocks::load();
            for h in &a[2..] {
                match h.parse::<u32>().ok().and_then(|h| b.by_hash(h)) {
                    Some(s) => println!("{h} {} {:?}", s.name, s.states.0),
                    None => println!("{h} ?"),
                }
            }
        }
        "defaults" => {
            // 全ブロックの「名前 既定の状態の番号」（BDS の setblock の結果と突き合わせる。tools/use-cmp/README.md）
            let b = karo_server::data::Blocks::load();
            let mut seen = std::collections::HashSet::new();
            for s in &b.states {
                if seen.insert(s.name.clone()) {
                    if let Some(d) = b.default_of(&s.name) {
                        println!("{} {}", s.name, d.network_hash);
                    }
                }
            }
        }
        "items" => {
            // 全アイテムの「番号 名前」（試験用クライアントの「物が出た: id=」を名前に直す。tools/use-cmp/drops.py）
            for i in karo_server::data::vanilla_items() {
                println!("{} {}", i.runtime_id, i.name);
            }
        }
        "blocks" => {
            let b = karo_server::data::Blocks::load();
            // 数字だけなら、ネットワークの番号（ハッシュ）から引く
            let want: Vec<u32> = a[2..].iter().filter_map(|v| v.parse().ok()).collect();
            for s in &b.states {
                if want.contains(&s.network_hash) {
                    println!("{} {} {:?}", s.network_hash, s.name, s.states.0);
                } else if want.is_empty() && s.name.contains(&a[2]) {
                    println!("{} {:?}", s.name, s.states.0);
                }
            }
        }
        "fortress-try" => {
            // karo-worldgen fortress-try <種> cx0 cz0 cx1 cz1: その範囲のどのチャンクを始まりにしても要塞を作ってみて、部品の箱を出す
            // （12/19 BDS の要塞の部品が Java の作り方と同じかを確かめるため。始まりの場所を決める計算は通さない）
            let seed: i64 = a[2].parse().unwrap();
            let n = |i: usize| a[i].parse::<i32>().unwrap();
            for cx in n(3)..=n(5) {
                for cz in n(4)..=n(6) {
                    let ps = worldgen::structure::fortress::generate(seed, cx, cz);
                    let v: Vec<String> = ps.iter().map(|p| { let b = p.core().bb; format!("{},{},{},{},{},{}", b.x0, b.y0, b.z0, b.x1, b.y1, b.z1) }).collect();
                    println!("{cx} {cz} {}", v.join(" "));
                }
            }
        }
        "fortresses" => {
            // karo-worldgen fortresses <種> cx0 cz0 cx1 cz1: ネザーのその範囲に始まりのある要塞と部品の箱（12/18 BDS の要塞と比べる）
            let seed: i64 = a[2].parse().unwrap();
            let n = |i: usize| a[i].parse::<i32>().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, 1);
            let st = &ow.structures;
            let mut seen = std::collections::HashSet::new();
            for cx in n(3)..=n(5) {
                for cz in n(4)..=n(6) {
                    for s in st.starts_in_chunk(&ow.dim, cx, cz) {
                        if !st.key_of(&s).ends_with("fortress") || !seen.insert((s.bb.x0, s.bb.y0, s.bb.z0)) {
                            continue;
                        }
                        println!("要塞 {:?} 部品 {}", [s.bb.x0, s.bb.y0, s.bb.z0, s.bb.x1, s.bb.y1, s.bb.z1], s.pieces.len());
                        for p in &s.pieces {
                            let b = p.core().bb;
                            println!("  {} {} {} {} {} {}", b.x0, b.y0, b.z0, b.x1, b.y1, b.z1);
                        }
                    }
                }
            }
        }
        "gen" => {
            let seed: i64 = a[2].parse().unwrap();
            let cx: i32 = a[3].parse().unwrap();
            let cz: i32 = a[4].parse().unwrap();
            let n: i32 = a.get(5).and_then(|v| v.parse().ok()).unwrap_or(1);
            let t = Instant::now();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            eprintln!("用意 {:?}  RSS {} KB", t.elapsed(), rss_kb());
            let names = bedrock_biome_names();
            let mut st = Stats::default();
            let t = Instant::now();
            let mut digest = std::collections::hash_map::DefaultHasher::new();
            let mut cache = worldgen::pool::ProtoCache::new(std::env::var("WG_CACHE").ok().and_then(|v| v.parse().ok()).unwrap_or(64));
            for i in 0..n {
                for j in 0..n {
                    let g = worldgen::pool::generate(&ow, &mut cache, cx + i, cz + j);
                    {
                        use std::hash::{Hash};
                        g.blocks.hash(&mut digest);
                        g.biomes.hash(&mut digest);
                        g.heights.hash(&mut digest);
                        g.water_layer.hash(&mut digest);
                    }
                    st.add(&to_bchunk(&ow, &g), &|id| names.get(&id).cloned().unwrap_or(id.to_string()));
                }
            }
            let el = t.elapsed();
            eprintln!("{} チャンク {:?}（1 チャンク {:.1} ms）  RSS(最大) {} KB", n * n, el, el.as_secs_f64() * 1000.0 / (n * n) as f64, rss_kb());
            {
                use std::sync::atomic::Ordering::Relaxed;
                let pr = &worldgen::terrain::PROF;
                let (b, r, s, c) = (pr[0].load(Relaxed), pr[1].load(Relaxed), pr[2].load(Relaxed), pr[3].load(Relaxed));
                let tot = el.as_micros() as u64;
                eprintln!(
                    "1 段目 {c} 回（{:.2} 回/チャンク）: バイオーム {} ms・岩と流体 {} ms・地表 {} ms・残り（地物・数え） {} ms",
                    c as f64 / (n * n) as f64,
                    b / 1000,
                    r / 1000,
                    s / 1000,
                    tot.saturating_sub(b + r + s) / 1000
                );
            }
            eprintln!("中身のハッシュ {:016x}", std::hash::Hasher::finish(&digest));
            if std::env::var("WG_NOSTATS").is_ok() {
                return;
            }
            st.print("karo-server");
        }
        "lavagrass" => {
            // karo-worldgen lavagrass <種> <cx> <cz> <n>: 溶岩のすぐ上・すぐ下・横にある草ブロック・草花を数える
            let seed: i64 = a[2].parse().unwrap();
            let (cx, cz, n): (i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(128);
            let mut cnt: BTreeMap<String, u64> = BTreeMap::new();
            for i in 0..n {
                for j in 0..n {
                    let g = worldgen::pool::generate(&ow, &mut cache, cx + i, cz + j);
                    let h = g.height as usize;
                    let nm = |b: u16| ow.reg.name(b).trim_start_matches("minecraft:");
                    for c in 0..256 {
                        let col = &g.blocks[c * h..(c + 1) * h];
                        for yi in 1..h - 1 {
                            let b = nm(col[yi]);
                            if !(b == "grass_block" || b == "short_grass" || b == "tall_grass" || b == "fern" || b == "dirt") {
                                continue;
                            }
                            let lava = |x: u16| nm(x).contains("lava");
                            let k = if lava(col[yi - 1]) { "lava_below" } else if lava(col[yi + 1]) { "lava_above" } else { continue };
                            *cnt.entry(format!("{b} {k}")).or_default() += 1;
                            if std::env::var("LG_PER").is_ok() {
                                println!("at {} {} {} {b} {k}", (cx + i) * 16 + (c / 16) as i32, yi as i32 + g.min_y, (cz + j) * 16 + (c % 16) as i32);
                            }
                        }
                    }
                }
            }
            for (k, v) in cnt {
                println!("{k}: {v}");
            }
        }
        "coral" => {
            // karo-worldgen coral <種> <cx> <cz> <n>: サンゴの柱の長さ・水面までの近さ・サンゴの上の海草・水の層が要るのに無い物を数える
            let seed: i64 = a[2].parse().unwrap();
            let (cx, cz, n): (i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(128);
            let (mut blocks, mut runs, mut grass_on, mut near, mut fans, mut fans_dry) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
            let mut hist = [0u64; 24];
            for i in 0..n {
                for j in 0..n {
                    let g = worldgen::pool::generate(&ow, &mut cache, cx + i, cz + j);
                    let h = g.height as usize;
                    let name = |b: u16| ow.reg.name(b).trim_start_matches("minecraft:").to_string();
                    if std::env::var("CORAL_PER").is_ok() {
                        let n = g.blocks.iter().filter(|&&b| { let s = ow.reg.name(b); s.ends_with("_coral_block") && !s.contains("dead") }).count();
                        let f = g.blocks.iter().filter(|&&b| { let s = ow.reg.name(b); s.ends_with("_coral") || s.ends_with("_coral_fan") || s.ends_with("_coral_wall_fan") }).count();
                        let sg = g.blocks.iter().filter(|&&b| ow.reg.name(b).contains("seagrass")).count();
                        println!("per {} {} {n} {f} {sg}", cx + i, cz + j);
                    }
                    for c in 0..256 {
                        let col = &g.blocks[c * h..(c + 1) * h];
                        let mut run = 0usize;
                        for yi in 0..=h {
                            let nm = if yi < h { name(col[yi]) } else { String::new() };
                            let is_block = nm.ends_with("_coral_block") && !nm.starts_with("dead");
                            if is_block {
                                blocks += 1;
                                run += 1;
                                // 上 3 つのうちに水が無い（水面のすぐ下）
                                if (1..=3).any(|d| yi + d < h && name(col[yi + d]) == "air") {
                                    near += 1;
                                }
                                if yi + 1 < h && name(col[yi + 1]).contains("seagrass") {
                                    grass_on += 1;
                                }
                            } else if run > 0 {
                                runs += 1;
                                hist[run.min(23)] += 1;
                                run = 0;
                            }
                            if yi < h && (nm.ends_with("_coral") || nm.ends_with("_coral_fan") || nm.ends_with("_coral_wall_fan") || nm == "sea_pickle") {
                                fans += 1;
                                let st = ow.reg.get(col[yi]);
                                if !st.props.iter().any(|(k, v)| k == "waterlogged" && v == "true") {
                                    fans_dry += 1;
                                }
                            }
                        }
                    }
                }
            }
            println!("サンゴブロック {blocks}・柱 {runs}（平均 {:.2}）・長さの分布 {:?}", blocks as f64 / runs.max(1) as f64, &hist[1..]);
            println!("水面から 3 以内のサンゴブロック {near}・サンゴブロックの上の海草 {grass_on}・サンゴ/扇/シーピクルス {fans}（waterlogged なし {fans_dry}）");
        }
        "seam" => {
            // チャンクの境目の段差を数える: seam <種> <cx> <cz> <n> [proto]
            // 地面（is_terrain）の高さと葉のいちばん上を柱ごとに求め、となりの柱との差が 2 以上の組を、境目をまたぐ組とチャンクの中の組で分けて数える。
            // proto を付けると地物の前（1 段目）だけを見る
            let seed: i64 = a[2].parse().unwrap();
            let (cx, cz, n): (i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
            let only_proto = a.get(6).map(|s| s == "proto").unwrap_or(false);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let w = (n * 16) as usize;
            let mut ground = vec![0i32; w * w];
            let mut leaf = vec![i32::MIN; w * w];
            let mut cache = worldgen::pool::ProtoCache::new(64);
            for i in 0..n {
                for j in 0..n {
                    let g = if only_proto {
                        let p = ow.proto(cx + i, cz + j);
                        worldgen::Generated { cx: cx + i, cz: cz + j, min_y: p.min_y, height: p.height, blocks: p.blocks.clone(), water_layer: vec![], biomes: vec![], heights: [0; 256], block_entities: vec![], entities: vec![] }
                    } else {
                        worldgen::pool::generate(&ow, &mut cache, cx + i, cz + j)
                    };
                    let h = g.height as usize;
                    let mut nm: HashMap<u16, (bool, bool)> = HashMap::new();
                    for x in 0..16usize {
                        for z in 0..16usize {
                            let base = (x * 16 + z) * h;
                            let (mut gh, mut lh) = (i32::MIN, i32::MIN);
                            for yi in (0..h).rev() {
                                let b = g.blocks[base + yi];
                                let (t, l) = *nm.entry(b).or_insert_with(|| {
                                    let n = wb::to_bedrock(ow.reg.get(b)).0;
                                    (is_terrain(&n), n.contains("leaves"))
                                });
                                if l && lh == i32::MIN {
                                    lh = yi as i32 + g.min_y;
                                }
                                if t {
                                    gh = yi as i32 + g.min_y;
                                    break;
                                }
                            }
                            let k = (i as usize * 16 + x) * w + j as usize * 16 + z;
                            ground[k] = gh;
                            leaf[k] = lh;
                        }
                    }
                }
            }
            // [境目/中][差>=2 の数, 差>=3, 組の数, 葉が片側だけ]
            let mut c = [[0u64; 4]; 2];
            let mut worst: Vec<(i32, i32, i32, i32)> = vec![];
            for x in 0..w {
                for z in 0..w {
                    for (dx, dz) in [(1usize, 0usize), (0, 1)] {
                        let (x2, z2) = (x + dx, z + dz);
                        if x2 >= w || z2 >= w {
                            continue;
                        }
                        let edge = if dx == 1 { x2 % 16 == 0 } else { z2 % 16 == 0 };
                        let (a1, a2) = (ground[x * w + z], ground[x2 * w + z2]);
                        let d = (a1 - a2).abs();
                        let e = &mut c[if edge { 0 } else { 1 }];
                        e[2] += 1;
                        if d >= 2 {
                            e[0] += 1;
                        }
                        if d >= 3 {
                            e[1] += 1;
                            if edge && worst.len() < 20 {
                                worst.push((cx * 16 + x as i32, cz * 16 + z as i32, a1, a2));
                            }
                        }
                        let (l1, l2) = (leaf[x * w + z], leaf[x2 * w + z2]);
                        if (l1 == i32::MIN) != (l2 == i32::MIN) {
                            e[3] += 1;
                            if edge && std::env::var("SEAM_LEAF").is_ok() && e[3] <= 15 {
                                println!("  葉の境目 x={} z={} 葉 {} → {}（地面 {} → {}）", cx * 16 + x as i32, cz * 16 + z as i32, l1, l2, a1, a2);
                            }
                        }
                    }
                }
            }
            for (name, e) in [("境目", c[0]), ("中", c[1])] {
                let r = |v: u64| v as f64 * 100.0 / e[2].max(1) as f64;
                println!("{name}: 組 {}・差2以上 {} ({:.2}%)・差3以上 {} ({:.2}%)・葉が片側だけ {} ({:.2}%)", e[2], e[0], r(e[0]), e[1], r(e[1]), e[3], r(e[3]));
            }
            for (x, z, a1, a2) in worst {
                println!("  境目の段差 x={x} z={z} 高さ {a1} → {a2}");
            }
        }
        "proto" => {
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let n: i32 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(16);
            let t = Instant::now();
            for i in 0..n {
                let _ = ow.proto(i, 0);
            }
            eprintln!("1 段目 {n} 個 {:?}（1 つ {:.1} ms）RSS {} KB", t.elapsed(), t.elapsed().as_secs_f64() * 1000.0 / n as f64, rss_kb());
            let p = &worldgen::terrain::PROF;
            let c = p[3].load(std::sync::atomic::Ordering::Relaxed).max(1) as f64;
            eprintln!("  角を埋める {:.1} ms", worldgen::density::FILL_US.load(std::sync::atomic::Ordering::Relaxed) as f64 / c / 1000.0);
            eprintln!("  内訳(1 つ): バイオーム {:.1} ms・岩と流体 {:.1} ms・地表 {:.1} ms", p[0].load(std::sync::atomic::Ordering::Relaxed) as f64 / c / 1000.0, p[1].load(std::sync::atomic::Ordering::Relaxed) as f64 / c / 1000.0, p[2].load(std::sync::atomic::Ordering::Relaxed) as f64 / c / 1000.0);
        }
        "pcol" => {
            // 1 本の柱を、洞窟を掘る前（ノイズだけ）と掘ったあとで並べる: pcol 種 x z y0 y1
            let seed: i64 = a[2].parse().unwrap();
            let (x, z, y0, y1): (i32, i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap(), a[6].parse().unwrap());
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let p0 = ow.dim.proto(x >> 4, z >> 4);
            let p1 = ow.proto(x >> 4, z >> 4);
            for y in (y0..=y1).rev() {
                let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
                println!("{x} {y} {z}  ノイズ {}  洞窟のあと {}", ow.reg.name(p0.get(lx, y, lz)), ow.reg.name(p1.get(lx, y, lz)));
            }
        }
        "bcol" => {
            // 次元ごとのチャンクの数と、1 チャンクの (0,0) の柱・パレット・バイオーム
            let (dim, x, z): (i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
            let mut count: BTreeMap<i32, usize> = BTreeMap::new();
            for r in DbIter::open(std::path::Path::new(&a[2]), DbFilter { file: None }).expect("db") {
                let r = r.expect("rec");
                let Some(k) = bedrock::parse_chunk_key(&r.key) else { continue };
                if k.tag == bedrock::TAG_VERSION {
                    *count.entry(k.pos.dim).or_default() += 1;
                }
                if (k.pos.dim, k.pos.x, k.pos.z) != (dim, x, z) {
                    continue;
                }
                match k.tag {
                    bedrock::TAG_SUBCHUNK => {
                        let Some(s) = bedrock::decode_subchunk(&r.value) else { continue };
                        for (li, l) in s.layers.iter().enumerate() {
                            let pal: Vec<String> = l.palette.iter().map(|p| karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(p), karo_server::proto::nbt::Enc::LittleEndian).ok().and_then(|c| c.str("name").map(String::from)).unwrap_or_default()).collect();
                            if let Some(f) = a.get(6) {
                                for p in &l.palette {
                                    if let Ok(c) = karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(p), karo_server::proto::nbt::Enc::LittleEndian) {
                                        if c.str("name").is_some_and(|n| n.contains(f.as_str())) {
                                            println!("状態 {:?}", c.get("states"));
                                        }
                                    }
                                }
                                continue;
                            }
                            let bits = l.bits();
                            let col: Vec<String> = (0..16usize)
                                .map(|y| {
                                    let pi = if bits == 0 { 0 } else { let per = 32 / bits as usize; ((l.words[y / per] >> ((y % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize };
                                    pal.get(pi).cloned().unwrap_or_default().trim_start_matches("minecraft:").to_string()
                                })
                                .collect();
                            println!("sub {:?} 層{li} パレット {:?}\n   (0,0) の y 0..15: {:?}", k.sub, pal, col);
                        }
                    }
                    bedrock::TAG_DATA3D => {
                        let b = parse_data3d(&r.value);
                        let names = bedrock_biome_names();
                        let mut set: Vec<String> = b.iter().map(|id| names.get(id).cloned().unwrap_or(id.to_string())).collect();
                        set.sort();
                        set.dedup();
                        let hm: Vec<i16> = r.value[..8].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
                        // 区切りの数（パレットの頭を数える）
                        let d = &r.value;
                        let (mut i, mut n) = (512usize, 0);
                        while i < d.len() {
                            let bits = d[i] >> 1;
                            i += 1;
                            n += 1;
                            if bits == 0x7f {
                                continue;
                            }
                            i += bedrock::word_count(bits) * 4;
                            let m = if bits == 0 { 1 } else { let m = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize; i += 4; m };
                            i += m * 4;
                        }
                        println!("Data3D 高さ(先頭) {hm:?} バイオーム {set:?} 区切り {n}・{} B", d.len());
                    }
                    t => println!("tag {t:#x} {} B 先頭 {:?}", r.value.len(), &r.value[..r.value.len().min(8)]),
                }
            }
            println!("次元ごとのチャンク数 {count:?}");
        }
        "reghash" => {
            // 地形生成が使うブロック全部が、BDS の表に（ハッシュで）あるか。無いと install_generated が false を返し、チャンクが入らない
            let blocks = karo_server::data::Blocks::load();
            let seed: i64 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut bad = 0;
            for j in ow.reg.list.iter() {
                let h = worldgen::bedrock::resolve(&blocks, j).unwrap_or(0);
                if h == 0 || blocks.by_hash(h).is_none() {
                    bad += 1;
                    println!("表に無い: {j:?} → {h}");
                }
            }
            println!("登録 {} 個・表に無い {bad} 個", ow.reg.list.len());
        }
        "gencheck" => {
            // バニラの試験: <前のワールド> <後のワールド> [数]。後にだけある地上のチャンクが、この場で作ったものと同じか
            use karo_server::world::kwf;
            let (before, after) = (std::path::Path::new(&a[2]), std::path::Path::new(&a[3]));
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(30);
            let blocks = karo_server::data::Blocks::load();
            let air = blocks.default_of("minecraft:air").map(|b| b.network_hash).unwrap_or(0);
            let list = |root: &std::path::Path| -> std::collections::BTreeSet<(i32, i32)> {
                let mut out = std::collections::BTreeSet::new();
                for (dim, rx, rz) in kwf::list_regions(root).unwrap_or_default() {
                    if dim != dimk() {
                        continue;
                    }
                    if let Ok(r) = kwf::Region::open(&kwf::region_path(root, dim, rx, rz)) {
                        for (x, z) in r.present() {
                            out.insert((rx * 32 + x, rz * 32 + z));
                        }
                    }
                }
                out
            };
            let old = list(before);
            let new: Vec<(i32, i32)> = list(after).into_iter().filter(|p| !old.contains(p)).collect();
            let seed = worldgen::server::seed_of(after).unwrap_or(0);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let hashes: Vec<u32> = ow.reg.list.iter().map(|j| worldgen::bedrock::resolve(&blocks, j).unwrap_or(0)).collect();
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let w = karo_server::world::source::KwfWorld::open(after, &blocks).expect("world").in_dim(dimk());
            let (mut ok, mut ng, mut solid) = (0, 0, 0u64);
            for &(cx, cz) in new.iter().take(max) {
                let g = worldgen::pool::generate(&ow, &mut cache, cx, cz);
                let h = g.height as usize;
                let mut bad = None;
                for (x, z) in [(0usize, 0usize), (7, 9), (15, 15)] {
                    for yi in 0..h {
                        let y = g.min_y + yi as i32;
                        let e = hashes[g.blocks[(x * 16 + z) * h + yi] as usize];
                        let got = w.block_at([cx * 16 + x as i32, y, cz * 16 + z as i32], &blocks, air, 0).unwrap_or(air);
                        if got != air {
                            solid += 1;
                        }
                        if got != e && bad.is_none() {
                            bad = Some((x, y, z, w.describe(got), w.describe(e)));
                        }
                    }
                }
                if std::env::var("GENCHECK_COL").is_ok() && bad.is_some() && ng == 0 {
                    for yi in 0..h.min(24) {
                        let y = g.min_y + yi as i32;
                        let e = hashes[g.blocks[yi] as usize];
                        let got = w.block_at([cx * 16, y, cz * 16], &blocks, air, 0).unwrap_or(air);
                        println!("    y {y}: 保存 {} / 作り直し {}", w.describe(got), w.describe(e));
                    }
                }
                match bad {
                    None => ok += 1,
                    Some(b) => {
                        ng += 1;
                        if ng <= 3 {
                            println!("  違う: チャンク {cx},{cz} {b:?}");
                        }
                    }
                }
            }
            println!("新しくできたチャンク {}（見たのは {}）: 同じ {ok}・違う {ng}・空気でないブロック {solid}", new.len(), new.len().min(max));
            if ok > 0 && ng == 0 && solid > 0 {
                println!("確認OK: 保存されていない所にバニラの地形ができ、作り直したものと同じ（{ok} チャンク）");
            } else {
                println!("確認NG: 同じ {ok}・違う {ng}・空気でない {solid}");
            }
        }
        "emptycheck" => {
            // emptycheck <ワールド> [数]（KARO_DIM）: 地形生成で作った（Data3D あり・BDS の 0x3f/0x40 なし）のに、サブチャンクが 1 つも無い
            // （全部空気の）チャンクを、今の地形生成で作り直して、本当に全部空気か確かめる。空気でないものがあれば、穴として保存されている
            use karo_server::world::kwf;
            let root = std::path::Path::new(&a[2]);
            let max: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
            let seed = worldgen::server::seed_of(root).unwrap_or(0);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(256);
            let (mut seen, mut empty_ok, mut holes) = (0usize, 0usize, vec![]);
            let mut list = vec![];
            for (dim, rx, rz) in kwf::list_regions(root).unwrap_or_default() {
                if dim != dimk() {
                    continue;
                }
                let Ok(mut r) = kwf::Region::open(&kwf::region_path(root, dim, rx, rz)) else { continue };
                for (lx, lz) in r.present() {
                    let (cx, cz) = (rx * 32 + lx, rz * 32 + lz);
                    let Ok(Some(c)) = r.read(ChunkPos { x: cx, z: cz, dim }) else { continue };
                    seen += 1;
                    let has = |t: u8| c.entries.iter().any(|e| e.tag == t && e.sub.is_none());
                    if has(bedrock::TAG_DATA3D) && !has(0x3f) && !has(0x40) && !c.entries.iter().any(|e| e.sub.is_some()) {
                        list.push((cx, cz));
                    }
                }
            }
            // 近いものを続けて作ると 1 段目の写しが効く
            list.sort_by_key(|&(x, z)| (z, x));
            let n = list.len();
            for &(cx, cz) in list.iter().take(max) {
                let g = worldgen::pool::generate(&ow, &mut cache, cx, cz);
                let solid = g.blocks.iter().filter(|&&b| b != worldgen::blocks::AIR).count();
                if solid == 0 {
                    empty_ok += 1;
                } else {
                    holes.push((cx, cz, solid));
                }
            }
            println!("チャンク {seen}・作ったのに全部空気 {n}（見たのは {}）: 作り直しても空気 {empty_ok}・作り直すと地形がある {}", n.min(max), holes.len());
            for (cx, cz, s) in holes.iter().take(30) {
                println!("  穴: {cx},{cz}（x {}〜{} z {}〜{}）作り直すと空気でないブロック {s}", cx * 16, cx * 16 + 15, cz * 16, cz * 16 + 15);
            }
        }
        "flatcheck" => {
            // フラットの試験: <前のワールド> <後のワールド>。後にだけある地上のチャンクの柱が、level.dat の層どおりか
            use karo_server::world::kwf;
            let (before, after) = (std::path::Path::new(&a[2]), std::path::Path::new(&a[3]));
            let blocks = karo_server::data::Blocks::load();
            let air = blocks.default_of("minecraft:air").map(|b| b.network_hash).unwrap_or(0);
            let list = |root: &std::path::Path| -> std::collections::BTreeSet<(i32, i32)> {
                let mut out = std::collections::BTreeSet::new();
                for (dim, rx, rz) in kwf::list_regions(root).unwrap_or_default() {
                    if dim != 0 {
                        continue;
                    }
                    if let Ok(r) = kwf::Region::open(&kwf::region_path(root, 0, rx, rz)) {
                        for (x, z) in r.present() {
                            out.insert((rx * 32 + x, rz * 32 + z));
                        }
                    }
                }
                out
            };
            let old = list(before);
            let new: Vec<(i32, i32)> = list(after).into_iter().filter(|p| !old.contains(p)).collect();
            let (_, js) = worldgen::server::generator_of(after);
            let layers = worldgen::server::flat_layers(js.as_deref());
            let (subs, _) = worldgen::server::flat_chunk(&layers, &blocks, air, 0);
            let mut want = vec![air; 384];
            for (sy, v, _) in &subs {
                for ly in 0..16usize {
                    want[((*sy as i32 * 16 + 64) as usize) + ly] = v[ly];
                }
            }
            let w = karo_server::world::source::KwfWorld::open(after, &blocks).expect("world");
            let (mut ok, mut ng) = (0, 0);
            for &(cx, cz) in &new {
                let mut bad = None;
                for (x, z) in [(0, 0), (7, 9), (15, 15)] {
                    for (i, &e) in want.iter().enumerate() {
                        let y = i as i32 - 64;
                        let got = w.block_at([cx * 16 + x, y, cz * 16 + z], &blocks, air, 0).unwrap_or(air);
                        if got != e && bad.is_none() {
                            bad = Some((x, y, z, w.describe(got), w.describe(e)));
                        }
                    }
                }
                match bad {
                    None => ok += 1,
                    Some(b) => {
                        ng += 1;
                        if ng <= 3 {
                            println!("  違う: チャンク {cx},{cz} {b:?}");
                        }
                    }
                }
            }
            println!("層 {:?}（下の y {}・バイオーム {}）", layers.1, layers.0, layers.2);
            println!("新しくできたチャンク {}: 層どおり {ok}・違う {ng}", new.len());
            if !new.is_empty() && ng == 0 {
                println!("確認OK: 保存されていない所が層どおりにできた（{ok} チャンク）");
            } else {
                println!("確認NG: 新しいチャンク {}・違う {ng}", new.len());
            }
        }
        "bds" => {
            let max: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(100000);
            let chunks = read_bds(std::path::Path::new(&a[2]), max, true);
            let names = bedrock_biome_names();
            let mut st = Stats::default();
            for c in chunks.values() {
                st.add(c, &|id| names.get(&id).cloned().unwrap_or(id.to_string()));
            }
            st.print("BDS");
        }
        "bgrid" => {
            // 違いの多いチャンクの、y でのバイオームを並べて見る
            let seed: i64 = a[2].parse().unwrap();
            let y: usize = (a[4].parse::<i32>().unwrap() + 64) as usize;
            let chunks = read_bds(std::path::Path::new(&a[3]), 400, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut shown = 0;
            for (&(x, z), b) in &chunks {
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                if b.biomes.is_empty() {
                    continue;
                }
                let diff = (0..256).filter(|c| b.biomes[c * 384 + y] != k.biomes[c * 384 + y]).count();
                if diff < 40 || b.biomes.is_empty() {
                    continue;
                }
                println!("チャンク {x},{z}: 違い {diff}");
                for zz in 0..16 {
                    let row = |c: &BChunk| (0..16).map(|xx| format!("{:>3}", c.biomes[(xx * 16 + zz) * 384 + y])).collect::<Vec<_>>().join("");
                    println!("  {}   |  {}", row(b), row(&k));
                }
                shown += 1;
                if shown >= 3 {
                    break;
                }
            }
        }
        "bshift" => {
            // BDS のバイオームと、こちらを (dx,dy,dz) ずらしたものの一致率
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(150);
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut ours: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
            for &(x, z) in chunks.keys() {
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                ours.insert((x, z), to_bchunk(&ow, &g).biomes);
            }
            let get = |wx: i32, yi: usize, wz: i32| -> Option<u32> {
                let k = ours.get(&(wx.div_euclid(16), wz.div_euclid(16)))?;
                if k.is_empty() { return None; }
                Some(k[((wx.rem_euclid(16) * 16 + wz.rem_euclid(16)) as usize) * 384 + yi])
            };
            let mut res = vec![];
            for dy in [-6i32, -4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 8] {
                for dx in -1..=3 {
                    for dz in -1..=4 {
                        let (mut n, mut same) = (0u64, 0u64);
                        for (&(cx, cz), b) in &chunks {
                            if b.biomes.is_empty() { continue; }
                            for c in 0..256usize {
                                let (lx, lz) = ((c / 16) as i32, (c % 16) as i32);
                                for yi in (8..376).step_by(16) {
                                    let bv = b.biomes[c * 384 + yi];
                                    let Some(v) = get(cx * 16 + lx + dx, (yi as i32 + dy) as usize, cz * 16 + lz + dz) else { continue };
                                    n += 1;
                                    if v == bv { same += 1; }
                                }
                            }
                        }
                        res.push((same as f64 / n.max(1) as f64, dx, dy, dz, n));
                    }
                }
            }
            res.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            for r in res.iter().take(12) { println!("dx {:>2} dy {:>2} dz {:>2}: {:.4} ({} 点)", r.1, r.2, r.3, r.0, r.4); }
            if let Some(r) = res.iter().find(|r| r.1 == 0 && r.2 == 0 && r.3 == 0) { println!("ずらし無し: {:.4}", r.0); }
        }
        "bexact" => {
            // バイオームをブロックごとの気候で選んだら BDS に近いか（地表の高さで比べる）
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(60);
            let step: i32 = a.get(5).and_then(|v| v.parse().ok()).unwrap_or(1);
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let d = &ow.dim;
            let ids = wb::biome_ids(&d.biomes);
            let mut ctx = worldgen::density::Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.height);
            let r = d.roots;
            let q = worldgen::biome::q;
            let offs: Vec<(i32, i32)> = vec![(0, 0), (2, 2), (-2, -2), (0, 2), (2, 0)];
            let mut same = vec![0u64; offs.len()];
            let mut n = 0u64;
            let (mut col, mut scratch) = (vec![], vec![]);
            for (&(cx, cz), b) in &chunks {
                if b.biomes.is_empty() { continue; }
                for c in 0..256usize {
                    let (lx, lz) = ((c / 16) as i32, (c % 16) as i32);
                    let base = c * 384;
                    let Some(yi) = (0..384).rev().find(|&yi| is_terrain(&b.names[b.col[base + yi] as usize])) else { continue };
                    let bv = b.biomes[base + yi];
                    n += 1;
                    for (oi, &(o, oy)) in offs.iter().enumerate() {
                        let qz = |v: i32| if step > 1 { v.div_euclid(step) * step } else { v };
                        let x = qz(cx * 16 + lx - o);
                        let z = qz(cz * 16 + lz - o);
                        let y = qz(yi as i32 - 64 - oy);
                        let climate = [
                            q(ctx.eval(r.temperature, x, 0, z)),
                            q(ctx.eval(r.vegetation, x, 0, z)),
                            q(ctx.eval(r.continents, x, 0, z)),
                            q(ctx.eval(r.erosion, x, 0, z)),
                            q(ctx.eval(r.ridges, x, 0, z)),
                        ];
                        let depth = [q(ctx.eval(r.depth, x, y, z))];
                        d.biomes.column(climate, &depth, &mut col, &mut scratch);
                        if ids[col[0] as usize] == bv { same[oi] += 1; }
                    }
                }
            }
            for (oi, o) in offs.iter().enumerate() { println!("ずらし {:?}: 同じ {:.2}%", o, same[oi] as f64 * 100.0 / n as f64); }
        }
        "bexact3" => {
            // 全部の高さで: xz はブロックごと、y の取り方を変えて比べる
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(30);
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let d = &ow.dim;
            let ids = wb::biome_ids(&d.biomes);
            let mut ctx = worldgen::density::Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.height);
            let r = d.roots;
            let q = worldgen::biome::q;
            let ymodes: Vec<(&str, fn(i32) -> i32)> = vec![
                ("y そのまま", |y| y),
                ("y を 4 で切る", |y| y.div_euclid(4) * 4),
                ("y を 4 で切って +2", |y| y.div_euclid(4) * 4 + 2),
                ("y-2 を 4 で切る", |y| (y - 2).div_euclid(4) * 4),
                ("y+2 を 4 で切る", |y| (y + 2).div_euclid(4) * 4),
                ("y を 8 で切る", |y| y.div_euclid(8) * 8),
            ];
            let mut same = vec![0u64; ymodes.len()];
            let mut fz = 0u64; let mut n = 0u64;
            let (mut col, mut scratch) = (vec![], vec![]);
            for (&(cx, cz), b) in &chunks {
                if b.biomes.is_empty() { continue; }
                let kb = { let mut cache = worldgen::pool::ProtoCache::new(16); let g = worldgen::pool::generate(&ow, &mut cache, cx, cz); to_bchunk(&ow, &g).biomes };
                for c in (0..256usize).step_by(3) {
                    let (lx, lz) = ((c / 16) as i32, (c % 16) as i32);
                    let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                    let climate = [
                        q(ctx.eval(r.temperature, x, 0, z)),
                        q(ctx.eval(r.vegetation, x, 0, z)),
                        q(ctx.eval(r.continents, x, 0, z)),
                        q(ctx.eval(r.erosion, x, 0, z)),
                        q(ctx.eval(r.ridges, x, 0, z)),
                    ];
                    for yi in (1..383).step_by(3) {
                        let bv = b.biomes[c * 384 + yi];
                        if kb[c * 384 + yi] == bv { fz += 1; }
                        n += 1;
                        for (mi, m) in ymodes.iter().enumerate() {
                            let y = (m.1)(yi as i32 - 64);
                            let depth = [q(ctx.eval(r.depth, x, y, z))];
                            d.biomes.column(climate, &depth, &mut col, &mut scratch);
                            if ids[col[0] as usize] == bv { same[mi] += 1; }
                        }
                    }
                }
            }
            println!("今のやり方: 同じ {:.2}%", fz as f64 * 100.0 / n as f64);
            for (mi, m) in ymodes.iter().enumerate() { println!("{}: 同じ {:.2}%", m.0, same[mi] as f64 * 100.0 / n as f64); }
        }
        "blockbio" => {
            // ブロックの数を、置かれた所のバイオームごとに BDS とこちらで比べる（高さの帯つき）
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a[4].parse().unwrap();
            let want: Vec<String> = a[5..].iter().map(|v| v.to_string()).collect();
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let names = bedrock_biome_names();
            let bn = |id: u32| names.get(&id).cloned().unwrap_or(id.to_string());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut cnt: HashMap<(String, String, i32), [u64; 2]> = HashMap::new();
            for (&(x, z), b) in &chunks {
                if b.biomes.is_empty() { continue; }
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                for (side, ch) in [(0usize, b), (1, &k)] {
                    for i in 0..256 * 384 {
                        let n = &ch.names[ch.col[i] as usize];
                        let n = n.trim_start_matches("minecraft:");
                        if want.iter().any(|w| w == n) {
                            let band = ((i % 384) as i32 - 64).div_euclid(32) * 32;
                            cnt.entry((n.to_string(), bn(ch.biomes[i]), band)).or_default()[side] += 1;
                        }
                    }
                }
            }
            let mut v: Vec<_> = cnt.into_iter().collect();
            v.sort_by(|a, b| (b.1[0] + b.1[1]).cmp(&(a.1[0] + a.1[1])));
            let nc = chunks.len() as f64;
            for ((n, bi, band), c) in v.iter().take(40) { println!("{n:<16} {bi:<22} y{band:>4}: BDS {:>7.1}  karo {:>7.1}", c[0] as f64 / nc, c[1] as f64 / nc); }
        }
        "live" => {
            // 骨粉・ボーナスチェストの口（feature_live.rs）を、作ったチャンクの上で試す。live 種 x z 名前（grass か bonemeal の表の名前） [地表からの y のずれ | =y0 [ずれ]]
            let seed: i64 = a[2].parse().unwrap();
            let (x, z): (i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
            let kind = a[5].as_str();
            let dy: i32 = a.get(6).and_then(|v| v.parse().ok()).unwrap_or(0);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut gs: HashMap<(i32, i32), worldgen::Generated> = HashMap::new();
            for cx in (x >> 4) - 1..=(x >> 4) + 1 { for cz in (z >> 4) - 1..=(z >> 4) + 1 { gs.insert((cx, cz), worldgen::pool::generate(&ow, &mut cache, cx, cz)); } }
            let g0 = &gs[&(x >> 4, z >> 4)];
            let h = g0.height;
            let top = g0.heights[((x & 15) * 16 + (z & 15)) as usize] as i32 - 1;
            // y のずれが "=64" の形なら、その高さから下へ空気でない最初のブロック（ネザーなど天井のある所）
            let y = match a.get(6).and_then(|v| v.strip_prefix('=')).and_then(|v| v.parse::<i32>().ok()) {
                Some(y0) => {
                    let col = ((x & 15) * 16 + (z & 15)) * h;
                    let mut y = y0;
                    while y > g0.min_y && ow.reg.name(g0.blocks[(col + (y - g0.min_y)) as usize]) == "minecraft:air" { y -= 1; }
                    y + a.get(7).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0)
                }
                None => top + dy,
            };
            println!("位置 {x} {y} {z} = {}", ow.reg.name(g0.blocks[(((x & 15) * 16 + (z & 15)) * h + (y - g0.min_y)) as usize]));
            let mut read = |bx: i32, by: i32, bz: i32| -> Option<u16> {
                let g = gs.get(&(bx >> 4, bz >> 4))?;
                if by < g.min_y || by >= g.min_y + h { return None; }
                Some(g.blocks[(((bx & 15) * 16 + (bz & 15)) * h + (by - g.min_y)) as usize])
            };
            let biome = worldgen::structure::biome_at(&ow.dim, x, y, z);
            let whole = kind.ends_with("bonus_chest");
            let out = ow.features.place_live(&ow, kind, [x, y, z], biome, 99, (8, 10, 40), whole, &mut read);
            let Some(out) = out else { println!("置けない"); return; };
            let mut cnt: HashMap<String, usize> = HashMap::new();
            for (_, b) in &out.set { *cnt.entry(ow.reg.name(*b).to_string()).or_default() += 1; }
            println!("バイオーム {} 変わった {} 箱 {:?}", ow.dim.biomes.names[biome as usize], out.set.len(), out.bes.iter().map(|b| b.0).collect::<Vec<_>>());
            for (k, v) in cnt { println!("  {k} {v}"); }
        }
        "spawn" => {
            // Java の NoiseSpawnFinder（内陸・川でない所を原点の近くから探す）の結果と、そのまわりの地表
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let (x, z) = worldgen::spawn::noise_spawn(&ow.dim);
            println!("種 {seed}: 気候で選んだ所 ({x}, {z})");
        }
        "trees" => {
            // 木の根元（丸太の下が土・草・ポドゾル）の数を、バイオームと丸太の種類ごとに比べる
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a[4].parse().unwrap();
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let names = bedrock_biome_names();
            let bn = |id: u32| names.get(&id).cloned().unwrap_or(id.to_string());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut cnt: HashMap<(String, String), [u64; 2]> = HashMap::new();
            for (&(x, z), b) in &chunks {
                if b.biomes.is_empty() { continue; }
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                for (side, ch) in [(0usize, b), (1, &k)] {
                    for c in 0..256 {
                        for yi in 1..384 {
                            let i = c * 384 + yi;
                            let n = ch.names[ch.col[i] as usize].trim_start_matches("minecraft:");
                            if !(n.ends_with("_log")) { continue; }
                            let below = ch.names[ch.col[i - 1] as usize].trim_start_matches("minecraft:");
                            if matches!(below, "dirt" | "grass_block" | "podzol" | "coarse_dirt" | "mud" | "rooted_dirt" | "moss_block") {
                                cnt.entry((n.to_string(), bn(ch.biomes[i]))).or_default()[side] += 1;
                            }
                        }
                    }
                }
            }
            let mut v: Vec<_> = cnt.into_iter().collect();
            v.sort_by(|a, b| (b.1[0] + b.1[1]).cmp(&(a.1[0] + a.1[1])));
            let nc = chunks.len() as f64;
            for ((n, bi), c) in v.iter().take(30) { println!("{n:<16} {bi:<22}: BDS {:>6.2}  karo {:>6.2}", c[0] as f64 / nc, c[1] as f64 / nc); }
        }
        "colstat" => {
            // そのブロックの縦の並び（つながった柱）の数と長さを比べる（昆布の長さなど）
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a[4].parse().unwrap();
            let want: Vec<String> = a[5..].iter().map(|v| v.to_string()).collect();
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut st = [[0u64; 3]; 2];
            let mut hist = [[0u64; 24]; 2];
            for &(x, z) in chunks.keys() {
                let b = &chunks[&(x, z)];
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                for (side, ch) in [(0usize, b), (1, &k)] {
                    for c in 0..256 {
                        let mut run = 0;
                        for yi in 0..=384 {
                            let hit = yi < 384 && want.iter().any(|w| ch.names[ch.col[c * 384 + yi] as usize].trim_start_matches("minecraft:") == w);
                            if hit {
                                run += 1;
                            } else if run > 0 {
                                st[side][0] += 1;
                                st[side][1] += run as u64;
                                hist[side][run.min(23)] += 1;
                                run = 0;
                            }
                        }
                    }
                }
            }
            for (side, nm) in ["BDS", "karo"].iter().enumerate() {
                println!("{nm}: 柱 {} 個・ブロック {}・平均の長さ {:.2}・長さの分布 {:?}", st[side][0], st[side][1], st[side][1] as f64 / st[side][0].max(1) as f64, &hist[side][1..]);
            }
        }
        "find" => {
            // BDS のチャンクから、その名前のブロックの位置と、まわり 4 方向のブロックを出す
            let chunks = read_bds(std::path::Path::new(&a[2]), 100000, false);
            let mut n = 0;
            for (&(cx, cz), b) in &chunks {
                for c in 0..256 {
                    for yi in 0..384 {
                        if b.names[b.col[c * 384 + yi] as usize].trim_start_matches("minecraft:") != a[3] { continue; }
                        let (lx, lz) = (c / 16, c % 16);
                        let nb = |dx: i32, dz: i32| -> String {
                            let (x, z) = (lx as i32 + dx, lz as i32 + dz);
                            if !(0..16).contains(&x) || !(0..16).contains(&z) { return "-".into(); }
                            b.names[b.col[(x as usize * 16 + z as usize) * 384 + yi] as usize].trim_start_matches("minecraft:").to_string()
                        };
                        println!("({}, {}, {}) 北 {} 南 {} 西 {} 東 {}", cx * 16 + lx as i32, yi as i32 - 64, cz * 16 + lz as i32, nb(0, -1), nb(0, 1), nb(-1, 0), nb(1, 0));
                        n += 1;
                        if n >= 8 { return; }
                    }
                }
            }
        }
        "states" => {
            // BDS のワールドで、名前に <文字> を含むブロックを、状態ごとに数える（層ごと・地上だけ）
            let f = a[3].clone();
            let mut cnt: BTreeMap<String, u64> = BTreeMap::new();
            for r in DbIter::open(std::path::Path::new(&a[2]), DbFilter { file: None }).expect("db") {
                let r = r.expect("rec");
                let Some(k) = bedrock::parse_chunk_key(&r.key) else { continue };
                if k.pos.dim != dimk() || k.tag != bedrock::TAG_SUBCHUNK {
                    continue;
                }
                let Some(s) = bedrock::decode_subchunk(&r.value) else { continue };
                for (li, l) in s.layers.iter().enumerate() {
                    let pal: Vec<Option<String>> = l
                        .palette
                        .iter()
                        .map(|p| {
                            let c = karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(p), karo_server::proto::nbt::Enc::LittleEndian).ok()?;
                            let n = c.str("name")?.to_string();
                            if !n.contains(f.as_str()) {
                                return None;
                            }
                            Some(format!("層{li} {n} {:?}", c.get("states")))
                        })
                        .collect();
                    if pal.iter().all(|p| p.is_none()) {
                        continue;
                    }
                    let bits = l.bits();
                    for i in 0..4096usize {
                        let pi = if bits == 0 { 0 } else { let per = 32 / bits as usize; ((l.words[i / per] >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize };
                        if let Some(Some(n)) = pal.get(pi) {
                            *cnt.entry(n.clone()).or_default() += 1;
                        }
                    }
                }
            }
            for (k, v) in cnt {
                println!("{v:>9} {k}");
            }
        }
        "yhist" => {
            // その名前のブロックの数を y ごとに比べる（8 ごと）
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a[4].parse().unwrap();
            let want: Vec<String> = a[5..].iter().map(|v| v.to_string()).collect();
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut h = [[0u64; 48]; 2];
            for &(x, z) in chunks.keys() {
                let b = &chunks[&(x, z)];
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                for (side, ch) in [(0usize, b), (1, &k)] {
                    for c in 0..256 {
                        for yi in 0..384 {
                            if want.iter().any(|w| ch.names[ch.col[c * 384 + yi] as usize].trim_start_matches("minecraft:") == w) {
                                h[side][yi / 8] += 1;
                            }
                        }
                    }
                }
            }
            for i in 0..48 {
                if h[0][i] + h[1][i] > 0 {
                    println!("y {:>4}..{:>4}: BDS {:>7}  karo {:>7}", i as i32 * 8 - 64, i as i32 * 8 - 57, h[0][i], h[1][i]);
                }
            }
        }
        "cross" => {
            // BDS で <名前> の所（y の範囲）に、karo では何があるか。逆向きも
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a[4].parse().unwrap();
            let name = a[5].clone();
            let (y0, y1): (i32, i32) = (a[6].parse().unwrap(), a[7].parse().unwrap());
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(64);
            let mut m: [BTreeMap<String, u64>; 2] = [BTreeMap::new(), BTreeMap::new()];
            for &(x, z) in chunks.keys() {
                let b = &chunks[&(x, z)];
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                for c in 0..256 {
                    for y in y0..=y1 {
                        let yi = (y + 64) as usize;
                        let nb = b.names[b.col[c * 384 + yi] as usize].trim_start_matches("minecraft:");
                        let nk = k.names[k.col[c * 384 + yi] as usize].trim_start_matches("minecraft:");
                        if nb == name && nk != name {
                            if std::env::var("CROSS_SHOW").is_ok() && m[0].values().sum::<u64>() % 400 == 0 {
                                let col = |ch: &BChunk| (y - 6..=y + 6).map(|yy| ch.names[ch.col[c * 384 + (yy + 64) as usize] as usize].trim_start_matches("minecraft:").chars().take(5).collect::<String>()).collect::<Vec<_>>().join(" ");
                                println!("({}, {y}, {}) BDS: {}\n             karo: {}", x * 16 + (c / 16) as i32, z * 16 + (c % 16) as i32, col(b), col(&k));
                            }
                            *m[0].entry(nk.to_string()).or_default() += 1;
                        }
                        if nk == name && nb != name {
                            *m[1].entry(nb.to_string()).or_default() += 1;
                        }
                    }
                }
            }
            for (i, t) in ["BDS だけ <名前>・karo では", "karo だけ <名前>・BDS では"].iter().enumerate() {
                let mut v: Vec<_> = m[i].iter().collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                println!("{t}: {:?}", &v[..v.len().min(10)]);
            }
        }
        "zoom" => {
            // BDS のバイオームの境目が 4 ブロックの格子に乗っているか
            let chunks = read_bds(std::path::Path::new(&a[2]), 300, true);
            let (mut inside, mut across, mut ny_in, mut ny_across) = (0u64, 0u64, 0u64, 0u64);
            for c in chunks.values() {
                if c.biomes.is_empty() {
                    continue;
                }
                for x in 0..15 {
                    for z in 0..16 {
                        for y in 0..384 {
                            if c.biomes[(x * 16 + z) * 384 + y] != c.biomes[((x + 1) * 16 + z) * 384 + y] {
                                if (x + 1) % 4 == 0 { across += 1 } else { inside += 1 }
                            }
                        }
                    }
                }
                for x in 0..16 {
                    for z in 0..16 {
                        for y in 0..383 {
                            if c.biomes[(x * 16 + z) * 384 + y] != c.biomes[(x * 16 + z) * 384 + y + 1] {
                                if (y + 1) % 4 == 0 { ny_across += 1 } else { ny_in += 1 }
                            }
                        }
                    }
                }
            }
            println!("x の変わり目: 格子の上 {across}・格子の中 {inside} / y の変わり目: 格子の上 {ny_across}・中 {ny_in}");
        }
        "bes" => {
            // 構造物の箱の中身とエンティティ: bes <種> <cx0> <cz0> <半径>（KARO_DIM で次元）
            let seed: i64 = a[2].parse().unwrap();
            let (x0, z0, r): (i32, i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap(), a[5].parse().unwrap());
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(256);
            for cx in x0 - r..=x0 + r {
                for cz in z0 - r..=z0 + r {
                    let g = worldgen::pool::generate(&ow, &mut cache, cx, cz);
                    for (p, be) in &g.block_entities {
                        println!("箱 {p:?} {be:?}");
                    }
                    for e in &g.entities {
                        println!("物 {e:?}");
                    }
                }
            }
        }
        "qbio" => {
            // チャンクの 4 ブロックごとの Java バイオーム（getNoiseBiome）: qbio 種 cx cz → 「qy qz qx 名前」（qy はワールドの下から）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let (cx, cz): (i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
            let p = ow.proto(cx, cz);
            let ny = (p.height / 4) as usize;
            for qy in 0..ny {
                for qz in 0..4usize {
                    for qx in 0..4usize {
                        let b = p.qbiomes[((qx + 4) * 12 + qz + 4) * ny + qy];
                        println!("{qy} {qz} {qx} {}", ow.dim.biomes.names[b as usize]);
                    }
                }
            }
        }
        "bpts" => {
            // BDS の写しと見比べる: bpts 種 < 「x,z,名前」の並び → 「x,z,BDS の名前,karo の統合版の名前」（y 64 の 4 ブロックごとのバイオーム）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let d = &ow.dim;
            let mut ctx = worldgen::density::Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.noise_height);
            let (mut col, mut scratch) = (vec![], vec![]);
            let qy = ((64 - d.min_y) / 4) as usize;
            for line in std::io::stdin().lines() {
                let line = line.unwrap();
                for t in line.split_whitespace() {
                    let f: Vec<&str> = t.split(',').collect();
                    if f.len() < 3 {
                        continue;
                    }
                    let (x, z): (i32, i32) = (f[0].parse().unwrap(), f[1].parse().unwrap());
                    d.biome_column(&mut ctx, x & !3, z & !3, &mut col, &mut scratch);
                    let n = &d.biomes.names[col[qy.min(col.len() - 1)] as usize];
                    println!("{x},{z},{},{}", f[2], worldgen::biome::bedrock_name(n));
                }
            }
        }
        "cbio" => {
            // 独自バイオームの置き換えの見積もり: cbio 種 biomes のフォルダ x0 z0 x1 z1（ブロック）→ 「x,z,統合版の名前」（4 ブロックごと・y 64）
            let seed: i64 = a[2].parse().unwrap();
            let mut defs = vec![];
            let mut files: Vec<_> = std::fs::read_dir(&a[3]).unwrap().filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            for (i, f) in files.iter().enumerate() {
                let j: serde_json::Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
                if let Some(mut d) = karo_server::game::bp::biome::parse(&j) {
                    d.id = 30000 + i as u16;
                    defs.push(d);
                }
            }
            let raw: &[u8] = include_bytes!("../../data/vanilla/1.26.66/biomes.json");
            let bj: serde_json::Value = serde_json::from_slice(raw).unwrap();
            let bid = |n: &str| bj.get(n).and_then(|e| e[0].as_u64()).map(|x| x as u32);
            let names: std::collections::HashMap<u32, String> = bj.as_object().unwrap().iter().filter_map(|(k, v)| v[0].as_u64().map(|i| (i as u32, k.clone()))).collect();
            let c = worldgen::custom_biome::Custom::from_defs(&defs, seed, &bid, &|_| Some(0)).expect("置き換えが無い");
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let d = &ow.dim;
            let ids = worldgen::bedrock::biome_ids(&d.biomes);
            let mut ctx = worldgen::density::Ctx::new(&d.graph, 1 << 28, 1 << 28, d.min_y, d.noise_height);
            let (mut col, mut scratch) = (vec![], vec![]);
            let qy = ((64 - d.min_y) / 4) as usize;
            let v: Vec<i32> = a[4..8].iter().map(|x| x.parse().unwrap()).collect();
            for x in (v[0]..=v[2]).step_by(4) {
                for z in (v[1]..=v[3]).step_by(4) {
                    d.biome_column(&mut ctx, x & !3, z & !3, &mut col, &mut scratch);
                    let b = c.biome(ids[col[qy.min(col.len() - 1)] as usize], x >> 2, z >> 2);
                    let n = defs.iter().find(|d| d.id as u32 == b).map(|d| d.name.clone()).or_else(|| names.get(&b).cloned()).unwrap_or_default();
                    println!("{x},{z},{n}");
                }
            }
        }
        "bfind" => {
            // バイオームを探す: bfind 種 名前 y cx0 cz0 cx1 cz1 [間引き] [最大]（チャンクの真ん中・KARO_DIM で次元）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let want = ow.dim.biomes.id_of(&a[3]).expect("バイオームの名前");
            let v: Vec<i32> = a[4..9].iter().map(|x| x.parse().unwrap()).collect();
            let stp: usize = a.get(9).and_then(|x| x.parse().ok()).unwrap_or(1);
            let max: usize = a.get(10).and_then(|x| x.parse().ok()).unwrap_or(20);
            let mut n = 0;
            for cx in (v[1]..=v[3]).step_by(stp) {
                for cz in (v[2]..=v[4]).step_by(stp) {
                    if worldgen::structure::biome_at(&ow.dim, cx * 16 + 8, v[0], cz * 16 + 8) == want {
                        println!("{cx} {cz}");
                        n += 1;
                        if n >= max {
                            return;
                        }
                    }
                }
            }
        }
        "wlocate" => {
            // BDS の /locate と比べる: wlocate 種 構造物のキー(カンマ区切り) x1,z1 x2,z2 ...（結果は 始まりのチャンク）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new(seed);
            let keys: Vec<&str> = a[3].split(',').collect();
            let ids = ow.structures.struct_ids(&keys);
            for xz in &a[4..] {
                let (x, z): (i32, i32) = { let mut it = xz.split(','); (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap()) };
                let t = std::time::Instant::now() + std::time::Duration::from_secs(60);
                match ow.structures.locate_any(&ow.dim, &ids, x, z, 12, &|_, _| false, Some(t)) {
                    Some((p, c, st)) => println!("{x},{z} {} {} chunk {} {} box {} {} {} {} piece0 {:?}", p[0], p[2], c.0, c.1, st.bb.x0, st.bb.z0, st.bb.x1, st.bb.z1, st.pieces.first().map(|q| q.core().bb)),
                    None => println!("{x},{z} none"),
                }
            }
        }
        "surfcheck" => {
            // 独自バイオームの地表の確かめ（BDS と KDS を書き出した LevelDB で同じに数える）: surfcheck <db>
            // 柱のいちばん上の固いブロック（草花・葉・雪の層などは飛ばす）が独自の地表（mc:mineral_moss など）の柱について、
            // 上から 0〜3 段目の名前・地表の上の物、全体の目印のブロックの数を出す
            let chunks = read_bds(std::path::Path::new(&a[2]), 1_000_000, false);
            let soft = |n: &str| {
                ["leaves", "short_grass", "tall_grass", "fern", "bush", "crop", "litter", "snow_layer", "seagrass", "flower", "_log", "kelp", "vine", "sapling", "dandelion", "poppy", "tulip"]
                    .iter()
                    .any(|k| n.contains(k))
                    || n == "air"
                    || n.contains("water")
            };
            let custom_top = ["mc:mineral_moss", "mc:froststone", "mc:salt_crust", "mc:jade_slate", "mc:chalk_stone", "mc:ochre_stone", "mc:sulfur_stone", "mc:graphite_schist", "mc:mineral_slate", "mc:cobalt_shale"];
            let marks = ["mc:borax_crystal_block", "mc:fluorite_block", "mc:jade_block", "mc:ochre_block", "mc:fluorite_mosaic"];
            let mut depth: Vec<HashMap<String, u64>> = vec![HashMap::new(); 4];
            let mut above: HashMap<String, u64> = HashMap::new();
            let mut mark: HashMap<String, u64> = HashMap::new();
            let (mut cols, mut ccols) = (0u64, 0u64);
            for c in chunks.values() {
                for xz in 0..256usize {
                    cols += 1;
                    let at = |y: usize| c.names[c.col[xz * 384 + y] as usize].as_str();
                    for y in 0..384 {
                        if marks.contains(&at(y)) {
                            *mark.entry(at(y).to_string()).or_default() += 1;
                        }
                    }
                    let Some(top) = (0..384).rev().find(|&y| !soft(at(y).trim_start_matches("minecraft:"))) else { continue };
                    if !custom_top.contains(&at(top)) {
                        continue;
                    }
                    ccols += 1;
                    for (d, m) in depth.iter_mut().enumerate() {
                        if top >= d {
                            *m.entry(at(top - d).to_string()).or_default() += 1;
                        }
                    }
                    if top + 1 < 384 {
                        *above.entry(at(top + 1).to_string()).or_default() += 1;
                    }
                }
            }
            let show = |m: &HashMap<String, u64>| {
                let mut v: Vec<_> = m.iter().collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                v.iter().take(10).map(|(k, n)| format!("{k}:{n}")).collect::<Vec<_>>().join(" ")
            };
            println!("柱 {cols}・独自の地表の柱 {ccols}");
            for (d, m) in depth.iter().enumerate() {
                let ores: u64 = m.iter().filter(|(k, _)| k.ends_with("_ore")).map(|(_, n)| n).sum();
                println!("  {d} 段下: 鉱石 {ores}  {}", show(m));
            }
            println!("  地表の上: {}", show(&above));
            println!("目印のブロック（全体）: {}", show(&mark));
        }
        "sendtime" => {
            // チャンク 1 つを、人へ送る形にする時間（読む・展開・アンチ X-ray・詰める）。地形は作らない。
            //   WG_XRAY=0（隠さない）・vanilla（バニラの鉱石だけ）・all（生成ルールの鉱石も）。KARO_DIM=<次元> KARO_ROOT=… KARO_BP_DIRS=… karo-worldgen sendtime <ワールド> <数>
            use karo_server::world::{kwf, source::KwfWorld, xray};
            let root = std::path::Path::new(&a[2]);
            let server = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
            let mut blocks = karo_server::data::Blocks::load();
            karo_server::game::addon::init(&server, Some(root));
            if let Some(ad) = karo_server::game::addon::get() {
                ad.add_states(&mut blocks);
            }
            let air = blocks.default_of("minecraft:air").unwrap().network_hash;
            let mode = std::env::var("WG_XRAY").unwrap_or_else(|_| "all".into());
            let placed = if mode == "all" { xray::placed_ores(karo_server::game::bp::feature::all()) } else { Default::default() };
            xray::init(&blocks, air, mode != "0", &placed, &[], &|_| true);
            let mut list: Vec<ChunkPos> = vec![];
            for (dim, rx, rz) in kwf::list_regions(root).unwrap() {
                if dim == dimk() {
                    list.extend(kwf::Region::open(&kwf::region_path(root, dim, rx, rz)).unwrap().present().into_iter().map(|(x, z)| ChunkPos { x: rx * 32 + x, z: rz * 32 + z, dim }));
                }
            }
            // 人が歩くときのように、となりへ順に。多すぎるときは始めの数だけ
            list.sort_unstable_by_key(|p| (p.x.div_euclid(16), p.z.div_euclid(16), p.x, p.z));
            list.truncate(a[3].parse().unwrap());
            let mut ms: Vec<f64> = vec![f64::MAX; list.len()];
            let mut first = vec![];
            for k in 0..3 {
                let w = KwfWorld::open(root, &blocks).unwrap().in_dim(dimk());
                for (i, &pos) in list.iter().enumerate() {
                    let t = Instant::now();
                    let n = w.network_parts(pos, &blocks, air, air, None, true);
                    let d = t.elapsed().as_secs_f64() * 1000.0;
                    std::hint::black_box(n.is_ok());
                    ms[i] = ms[i].min(d);
                    if k == 0 {
                        first.push(d);
                    }
                }
            }
            use std::sync::atomic::Ordering::Relaxed;
            let (n, ns, hid) = (xray::STAT_CHUNKS.load(Relaxed), xray::STAT_NS.load(Relaxed), xray::STAT_HIDDEN.load(Relaxed));
            for (what, v) in [("3 回のうち速い方", &mut ms), ("1 回目", &mut first)] {
                v.sort_by(f64::total_cmp);
                let m = v.len();
                println!("{mode} {what}: {m} チャンク・平均 {:.3} ms・中央 {:.3}・90% {:.3}・99% {:.3}・最大 {:.3}", v.iter().sum::<f64>() / m as f64, v[m / 2], v[m * 9 / 10], v[m * 99 / 100], v[m - 1]);
            }
            println!("{mode} アンチ X-ray だけ: 1 チャンク平均 {:.1} µs・隠した鉱石 1 チャンク {:.1}", ns as f64 / n.max(1) as f64 / 1000.0, hid as f64 / n.max(1) as f64);
        }
        "backfill" => {
            // できているチャンクへ鉱石をあとから足すのを、本体を起動せずに通す: 前の中身 → 送る形にする（ここで足される）→ 保存 → 開き直して中身を突き合わせる。
            //   KARO_DIM=<1 か 2> KARO_ROOT=<サーバー> KARO_BP_DIRS=<パックの置き場所> karo-worldgen backfill <写し>（level.dat の種・world_behavior_packs.json のパック）
            use karo_server::world::{backfill as bf, kwf, source::KwfWorld};
            use std::collections::HashSet;
            let root = std::path::Path::new(&a[2]);
            let server = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
            let mut blocks = karo_server::data::Blocks::load();
            karo_server::game::addon::init(&server, Some(root));
            if let Some(ad) = karo_server::game::addon::get() {
                ad.add_states(&mut blocks);
            }
            let air = blocks.default_of("minecraft:air").unwrap().network_hash;
            worldgen::server::start(root, &blocks, air);
            let feats = worldgen::server::pack_feats(dimk()).expect("この次元の生成ルールが無い");
            let ores: HashSet<&str> = feats.ore_blocks().iter().filter_map(|h| blocks.by_hash(*h)).map(|b| b.name.as_str()).collect();
            println!("次元 {}・鉱石 {ores:?}", dimk());
            // ファイルを直に読む（足さない）。チャンクごとに (前の KDS か, 版, ブロックの名前の並び（サブチャンクの y → 4096 個）, ほかの記録)
            type Whole = (bool, Vec<u8>, BTreeMap<i8, Vec<u32>>, Vec<(u8, Option<i8>, Vec<u8>)>);
            let mut names: Vec<String> = vec![];
            let read_all = |names: &mut Vec<String>| -> BTreeMap<(i32, i32), Whole> {
                let mut out = BTreeMap::new();
                let mut ids: HashMap<String, u32> = names.iter().cloned().enumerate().map(|(i, n)| (n, i as u32)).collect();
                for (dim, rx, rz) in kwf::list_regions(root).unwrap() {
                    if dim != dimk() {
                        continue;
                    }
                    let mut reg = kwf::Region::open(&kwf::region_path(root, dim, rx, rz)).unwrap();
                    let st: Vec<u32> = (reg.states.list.iter())
                        .map(|b| {
                            // 状態まで含めて比べる（名前＋状態の NBT）
                            let c = karo_server::proto::nbt::read_compound(&mut karo_server::proto::io::Reader::new(b), karo_server::proto::nbt::Enc::LittleEndian).unwrap();
                            let n = format!("{} {:?}", c.str("name").unwrap_or(""), c.get("states"));
                            *ids.entry(n.clone()).or_insert_with(|| {
                                names.push(n);
                                names.len() as u32 - 1
                            })
                        })
                        .collect();
                    for (lx, lz) in reg.present() {
                        let pos = ChunkPos { x: rx * 32 + lx, z: rz * 32 + lz, dim };
                        let c = reg.read(pos).unwrap().unwrap();
                        let (mut ver, mut subs, mut rest) = (vec![], BTreeMap::new(), vec![]);
                        for e in &c.entries {
                            match (&e.payload, e.sub) {
                                (kwf::Payload::Sub { layers, .. }, Some(y)) => {
                                    let at = |l: &(u8, Vec<u32>, Vec<u32>), i: usize| {
                                        let bits = (l.0 >> 1) as usize;
                                        let k = if bits == 0 { 0 } else { (l.1[i / (32 / bits)] >> (i % (32 / bits) * bits)) as usize & ((1 << bits) - 1) };
                                        st[l.2[k] as usize]
                                    };
                                    subs.insert(y, (0..layers.len() * 4096).map(|i| at(&layers[i / 4096], i % 4096)).collect());
                                }
                                (kwf::Payload::Raw(v), sub) if e.tag == bedrock::TAG_VERSION && sub.is_none() => ver = v.clone(),
                                (kwf::Payload::Raw(v), sub) => rest.push((e.tag, sub, v.clone())),
                                _ => {}
                            }
                        }
                        out.insert((pos.x, pos.z), (bf::made_by_old_kds(&c), ver, subs, rest));
                    }
                }
                out
            };
            let is_ore = |names: &[String], i: u32| ores.contains(names[i as usize].split(' ').next().unwrap());
            let before = read_all(&mut names);
            let count = |names: &[String], w: &BTreeMap<(i32, i32), Whole>, old: bool| -> (usize, usize, Vec<i32>) {
                let mut ys = vec![];
                let mut n = 0;
                for c in w.iter().filter(|(p, _)| before.get(*p).is_some_and(|b| b.0 == old)).map(|(_, c)| c) {
                    // 地形のあるチャンクだけ（BDS が記録だけ書いた外周は数えない）
                    n += usize::from(!c.2.is_empty());
                    for (y, v) in &c.2 {
                        ys.extend((0..v.len().min(4096)).filter(|&i| is_ore(names, v[i])).map(|i| *y as i32 * 16 + (i & 15) as i32));
                    }
                }
                ys.sort_unstable();
                (n, ys.len(), ys)
            };
            let show = |what: &str, (n, m, ys): (usize, usize, Vec<i32>)| {
                let q = |k: usize| ys.get(k * (ys.len().max(1) - 1) / 10).copied().unwrap_or(0);
                println!("{what}: {n} チャンク・{m} マス（1 チャンク {:.3}）・高さ {}〜{} 1 割 {} 中央 {} 9 割 {}", m as f64 / n.max(1) as f64, q(0), q(10), q(1), q(5), q(9));
            };
            show("前  KDS 製", count(&names, &before, true));
            show("前  そのほか", count(&names, &before, false));
            // 送る形にする（人へ送るときと同じ道）。1 回目は足しながら、2 回目は開き直したあと
            let list: Vec<(i32, i32)> = before.keys().copied().collect();
            let pass = |what: &str| {
                let w = KwfWorld::open(root, &blocks).unwrap().in_dim(dimk());
                let mut ms: [Vec<f64>; 2] = Default::default();
                for &(x, z) in &list {
                    let t = Instant::now();
                    let _ = w.network_parts(ChunkPos { x, z, dim: dimk() }, &blocks, air, air, None, true);
                    ms[usize::from(before[&(x, z)].0)].push(t.elapsed().as_secs_f64() * 1000.0);
                }
                for (k, v) in ms.iter_mut().enumerate() {
                    v.sort_by(f64::total_cmp);
                    if let (Some(max), n) = (v.last(), v.len()) {
                        println!("{what} {}: 1 チャンクの時間 中央 {:.2} ms・99% {:.2} ms・最大 {max:.2} ms", ["そのほか", "KDS 製"][k], v[n / 2], v[n * 99 / 100]);
                    }
                }
                let [n, cells, skips, ns, max] = bf::take_stats();
                println!("{what}: 足した {n} チャンク・{cells} マス・人の手のそばかもしれず飛ばした {skips} マス・足す分だけの時間 平均 {:.2} ms 最長 {:.2} ms・保存待ち {}", ns as f64 / n.max(1) as f64 / 1e6, max as f64 / 1e6, w.dirty());
                let t = Instant::now();
                println!("{what}: 保存 {:?} {:.1}s", w.save(), t.elapsed().as_secs_f64());
            };
            pass("1 回目");
            pass("2 回目");
            let after = read_all(&mut names);
            show("後  KDS 製", count(&names, &after, true));
            show("後  そのほか", count(&names, &after, false));
            // 突き合わせ: そのほか（BDS 製・新しい作り方）は 1 バイトも変わらない。KDS 製は、版の記録と、岩 → 鉱石のマスだけ
            let (mut same, mut diff, mut bad) = (0, 0, 0);
            let mut from: BTreeMap<String, u64> = BTreeMap::new();
            for (p, b) in &before {
                let Some(c) = after.get(p) else {
                    bad += 1;
                    continue;
                };
                if !b.0 {
                    if b == c {
                        same += 1;
                    } else {
                        bad += 1;
                    }
                    continue;
                }
                let mut ok = b.3 == c.3 && c.1 == [42] && b.2.len() == c.2.len();
                for (y, v) in &b.2 {
                    let Some(w) = c.2.get(y).filter(|w| w.len() == v.len()) else {
                        ok = false;
                        continue;
                    };
                    for (i, (o, n)) in v.iter().zip(w).enumerate().filter(|(_, (o, n))| o != n) {
                        ok &= i < 4096 && is_ore(&names, *n);
                        *from.entry(format!("{} → {}", names[*o as usize].split(' ').next().unwrap(), names[*n as usize].split(' ').next().unwrap())).or_default() += 1;
                    }
                }
                if ok {
                    diff += 1;
                } else {
                    bad += 1;
                }
            }
            println!("突き合わせ: 触っていない {same}・足した（岩 → 鉱石と版だけ） {diff}・おかしい {bad}・変わったマス {from:?}・増えたチャンク {}", after.len() - before.len());
        }
        "packores" => {
            // 行動パックの生成ルールで出る鉱石を、本体を起動せずに数える（BDS と比べるため）。本体と同じ道（worldgen::server の to_parts）を通す。
            //   KARO_DIM=<次元> KARO_ROOT=<サーバー> KARO_BP_DIRS=<パックの置き場所> karo-worldgen packores <種> <world_behavior_packs.json のあるフォルダ> <出す先> <cx0,cz0,cx1,cz1 か @「cx cz」の行のファイル>...
            // 出す先の行: C cx cz（作ったチャンク）・P x y z 名前 バイオーム（鉱石 1 マス）・H サブチャンク 名前 数・N 鉱石 となりのブロック 数・B バイオーム 数（1 チャンク 9 か所）
            // WG_VOL=<ファイル> があれば、中身をまるごと書く: 1 行目は名前の表（JSON）、あとはチャンクごとに cx cz（i32）・バイオーム 256 個（u16・y 40 か 0 の所）・ブロック（u16・(x*16+z)*高さ+y）
            use karo_server::worldgen::server::{to_parts, vanilla, Server};
            use std::fmt::Write as _;
            use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
            let seed: i64 = a[2].parse().unwrap();
            let root = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
            let mut blocks = karo_server::data::Blocks::load();
            karo_server::game::addon::init(&root, Some(std::path::Path::new(&a[3])));
            if let Some(ad) = karo_server::game::addon::get() {
                ad.add_states(&mut blocks);
            }
            let air = blocks.default_of("minecraft:air").unwrap().network_hash;
            let name: HashMap<u32, &str> = blocks.states.iter().map(|s| (s.network_hash, s.name.trim_start_matches("minecraft:"))).collect();
            let threads = std::env::var("KARO_WORLDGEN_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(2usize);
            let mut srv = vanilla(seed, dimk(), &blocks, air, air, threads);
            let mut list: Vec<(i32, i32)> = vec![];
            for w in &a[5..] {
                if let Some(f) = w.strip_prefix('@') {
                    list.extend(std::fs::read_to_string(f).unwrap().lines().filter_map(|l| {
                        let mut it = l.split_whitespace().map(|v| v.parse::<i32>().unwrap());
                        Some((it.next()?, it.next()?))
                    }));
                } else {
                    let v: Vec<i32> = w.split(',').map(|v| v.parse().unwrap()).collect();
                    list.extend((v[0]..=v[2]).flat_map(|x| (v[1]..=v[3]).map(move |z| (x, z))));
                }
            }
            // 近いチャンクを続けて作る（1 段目の写しを使い回す）
            list.sort_by_key(|&(x, z)| (x.div_euclid(8), z.div_euclid(8), x, z));
            let mut names: Vec<&str> = name.values().copied().collect();
            names.sort_unstable();
            names.dedup();
            let index: HashMap<u32, u16> = name.iter().map(|(h, n)| (*h, names.binary_search(n).unwrap() as u16)).collect();
            let vol = std::env::var("WG_VOL").ok().map(|f| {
                let mut w = std::io::BufWriter::new(std::fs::File::create(f).unwrap());
                std::io::Write::write_all(&mut w, format!("{}\n", serde_json::json!(names)).as_bytes()).unwrap();
                std::sync::Mutex::new(w)
            });
            let is_ore = |n: &str| n.ends_with("_ore") || matches!(n, "ancient_debris" | "mc:oil_block" | "mc:lime_stone" | "raw_iron_block" | "raw_copper_block");
            let (next, us) = (AtomicUsize::new(0), AtomicU64::new(0));
            type Sum = (String, HashMap<(i8, u32), u64>, HashMap<(u32, u32), u64>, BTreeMap<u32, u64>, Vec<worldgen::Generated>);
            let all: std::sync::Mutex<Sum> = Default::default();
            std::thread::scope(|sc| {
                for _ in 0..threads {
                    sc.spawn(|| {
                        let Server::Vanilla { shared, custom, biome_ids, .. } = &srv else { return };
                        let mut s: Sum = Default::default();
                        while let Some(&(cx, cz)) = list.get(next.fetch_add(1, Relaxed)) {
                            let t = Instant::now();
                            let g = shared.generate(cx, cz);
                            us.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
                            let (subs, _) = to_parts(&srv, &g);
                            let h = g.height as usize;
                            let biome = |x: usize, y: i32, z: usize| {
                                let b = biome_ids[g.biomes[(x * 16 + z) * h + (y - g.min_y).clamp(0, h as i32 - 1) as usize] as usize];
                                custom.as_ref().map_or(b, |(c, _)| c.biome(b, (cx * 16 + x as i32) >> 2, (cz * 16 + z as i32) >> 2))
                            };
                            if let Some(w) = &vol {
                                let mut rec: Vec<u8> = Vec::with_capacity(8 + 512 + 512 * h);
                                rec.extend(cx.to_le_bytes());
                                rec.extend(cz.to_le_bytes());
                                (0..256).for_each(|i| rec.extend((biome(i >> 4, if dimk() == 0 { 0 } else { 40 }, i & 15) as u16).to_le_bytes()));
                                let mut col = vec![index[&air]; 256 * h];
                                for (sy, v, _) in &subs {
                                    let y0 = (*sy as i32 * 16 - g.min_y) as usize;
                                    v.iter().enumerate().for_each(|(i, b)| col[(i >> 4) * h + y0 + (i & 15)] = index.get(b).copied().unwrap_or(0));
                                }
                                col.iter().for_each(|b| rec.extend(b.to_le_bytes()));
                                std::io::Write::write_all(&mut *w.lock().unwrap(), &rec).unwrap();
                            }
                            let _ = writeln!(s.0, "C {cx} {cz}");
                            for x in [2, 8, 13] {
                                for z in [2, 8, 13] {
                                    *s.3.entry(biome(x, if dimk() == 0 { 0 } else { 20 }, z)).or_default() += 1;
                                }
                            }
                            for (sy, v, _) in &subs {
                                for (i, b) in v.iter().enumerate() {
                                    *s.1.entry((*sy, *b)).or_default() += 1;
                                    let n = name.get(b).copied().unwrap_or("?");
                                    if !is_ore(n) {
                                        continue;
                                    }
                                    let (x, z, y) = (i >> 8, (i >> 4) & 15, i & 15);
                                    let wy = *sy as i32 * 16 + y as i32;
                                    let _ = writeln!(s.0, "P {} {wy} {} {n} {}", cx * 16 + x as i32, cz * 16 + z as i32, biome(x, wy, z));
                                    for (ok, j) in [(y < 15, i + 1), (y > 0, i.wrapping_sub(1)), (z < 15, i + 16), (z > 0, i.wrapping_sub(16)), (x < 15, i + 256), (x > 0, i.wrapping_sub(256))] {
                                        if ok && !is_ore(name.get(&v[j]).copied().unwrap_or("?")) {
                                            *s.2.entry((*b, v[j])).or_default() += 1;
                                        }
                                    }
                                }
                            }
                            if s.4.len() < 60 / threads {
                                s.4.push(g);
                            }
                        }
                        let mut o = all.lock().unwrap();
                        o.0 += &s.0;
                        s.1.into_iter().for_each(|(k, n)| *o.1.entry(k).or_default() += n);
                        s.2.into_iter().for_each(|(k, n)| *o.2.entry(k).or_default() += n);
                        s.3.into_iter().for_each(|(k, n)| *o.3.entry(k).or_default() += n);
                        o.4.extend(s.4);
                    });
                }
            });
            let (mut out, host, near, bio, keep) = all.into_inner().unwrap();
            let nm = |b: &u32| name.get(b).copied().unwrap_or("?");
            host.iter().for_each(|((sy, b), n)| { let _ = writeln!(out, "H {sy} {} {n}", nm(b)); });
            near.iter().for_each(|((o, b), n)| { let _ = writeln!(out, "N {} {} {n}", nm(o), nm(b)); });
            bio.iter().for_each(|(b, n)| { let _ = writeln!(out, "B {b} {n}"); });
            std::fs::write(&a[4], out).unwrap();
            // 生成ルールを当てる時間: 同じチャンクで、ルールを外したときとの差（1 本のスレッドで交互に）
            let mut ms = [0f64; 2];
            for _ in 0..5 {
                for on in [0, 1] {
                    let mut held = None;
                    if on == 0 {
                        if let Server::Vanilla { feats, .. } = &mut srv {
                            held = feats.take();
                        }
                    }
                    let t = Instant::now();
                    keep.iter().for_each(|g| { std::hint::black_box(to_parts(&srv, g)); });
                    ms[on] += t.elapsed().as_secs_f64() * 1000.0;
                    if on == 0 {
                        if let Server::Vanilla { feats, .. } = &mut srv {
                            *feats = held;
                        }
                    }
                }
            }
            let per = |v: f64| v / (5 * keep.len().max(1)) as f64;
            println!(
                "次元 {}・{} チャンク: 地形と地物 {:.2} ms/チャンク・統合版の形にする（ルールなし {:.3} ms → あり {:.3} ms/チャンク、{} 個のチャンクで 5 回ずつ）",
                dimk(),
                list.len(),
                us.load(Relaxed) as f64 / 1000.0 / list.len().max(1) as f64,
                per(ms[0]),
                per(ms[1]),
                keep.len()
            );
        }
        "maplocate" => {
            // 探検家の地図・宝の地図の行き先を、地図と同じ名前の読み替えで探す: maplocate 種 x z [行き先 ...]（既定は全部）
            let seed: i64 = a[2].parse().unwrap();
            let (x, z): (i32, i32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
            let ow = worldgen::Overworld::new(seed);
            let all = [
                "buriedtreasure", "monument", "mansion", "village_snowy", "village_taiga", "village_plains", "village_savanna", "village_desert", "jungle_temple", "swamp_hut",
                "trial_chambers", "abandoned_camp_bamboo_jungle", "abandoned_camp_birch_forest", "abandoned_camp_cherry_grove", "abandoned_camp_dappled_forest",
                "abandoned_camp_extreme_hills_plus_trees", "abandoned_camp_flower_forest", "abandoned_camp_pale_garden", "abandoned_camp_swampland", "buried_ancient_city",
                "buried_mineshaft", "desert_pyramid", "warm_ocean_ruins",
            ];
            let dests: Vec<&str> = if a.len() > 5 { a[5..].iter().map(|s| s.as_str()).collect() } else { all.to_vec() };
            for d in dests {
                let (st, radius, meta, deco) = karo_server::game::maps::explorer_dest(d);
                let keys = karo_server::game::maps::map_keys(st);
                let ids = ow.structures.struct_ids(&keys);
                let t = Instant::now();
                let found = if ids.is_empty() { None } else { ow.structures.locate_any(&ow.dim, &ids, x, z, radius, &|_, _| false, Some(Instant::now() + std::time::Duration::from_secs(120))) };
                match found {
                    Some((p, c, s)) => println!("{d:<42} {keys:?} meta {meta} 印 {deco}: [{}, {}, {}] chunk {} {} ({} ms) {}", p[0], p[1], p[2], c.0, c.1, t.elapsed().as_millis(), ow.structures.key_of(&s)),
                    None => println!("{d:<42} {keys:?} meta {meta} 印 {deco}: 見つからない（表にある名前 {} 個, {} ms）", ids.len(), t.elapsed().as_millis()),
                }
            }
        }
        "chbio" => {
            // チャンクの真ん中（海の底の 1 つ下）のバイオーム: chbio 種 cx,cz ...
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new(seed);
            for xz in &a[3..] {
                let (cx, cz): (i32, i32) = { let mut it = xz.split(','); (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap()) };
                let off: Vec<i32> = std::env::var("CH_OFF").unwrap_or("8,8".into()).split(',').map(|v| v.parse().unwrap()).collect();
                let (mx, mz) = (cx * 16 + off[0], cz * 16 + off[1]);
                let my = std::env::var("CH_Y").ok().and_then(|v| v.parse().ok()).unwrap_or(ow.dim.ocean_floor_height(mx, mz) - 1);
                let b = worldgen::structure::biome_at(&ow.dim, mx, my, mz) as usize;
                println!("{cx},{cz} y={my} {}", ow.dim.biomes.names[b]);
            }
        }
        "boxdump" => {
            // 箱の中のブロック（空気・水以外）: boxdump <種|bds:db> x0 y0 z0 x1 y1 z1
            let v: Vec<i32> = a[3..9].iter().map(|s| s.parse().unwrap()).collect();
            let (cx0, cz0, cx1, cz1) = (v[0] >> 4, v[2] >> 4, v[3] >> 4, v[5] >> 4);
            let mut chunks: BTreeMap<(i32, i32), BChunk> = BTreeMap::new();
            if let Some(db) = a[2].strip_prefix("bds:") {
                for (k, c) in read_bds(std::path::Path::new(db), 1_000_000, false) {
                    if k.0 >= cx0 && k.0 <= cx1 && k.1 >= cz0 && k.1 <= cz1 {
                        chunks.insert(k, c);
                    }
                }
            } else {
                let ow = worldgen::Overworld::new_dim(a[2].parse().unwrap(), dimk());
                let mut cache = worldgen::pool::ProtoCache::new(256);
                for x in cx0..=cx1 {
                    for z in cz0..=cz1 {
                        let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                        chunks.insert((x, z), to_bchunk(&ow, &g));
                    }
                }
            }
            for x in v[0]..=v[3] {
                for z in v[2]..=v[5] {
                    let Some(c) = chunks.get(&(x >> 4, z >> 4)) else { continue };
                    for y in v[1]..=v[4] {
                        let n = &c.names[c.col[(((x & 15) * 16 + (z & 15)) * 384 + y + 64) as usize] as usize];
                        let n = n.trim_start_matches("minecraft:");
                        if n != "air" && n != "water" && n != "flowing_water" {
                            println!("{x} {y} {z} {n}");
                        }
                    }
                }
            }
        }
        "jigover" => {
            // 構造物の部品どうしの箱の重なり（片方がもう片方を含むものは除く）: jigover <種> cx0 cz0 cx1 cz1 [刻み] [名前の一部]
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let v: Vec<i32> = a[3..7].iter().map(|x| x.parse().unwrap()).collect();
            let stp: usize = a.get(7).and_then(|x| x.parse().ok()).unwrap_or(1);
            let want = a.get(8).cloned().unwrap_or_default();
            let mut seen = std::collections::HashSet::new();
            for cx in (v[0]..=v[2]).step_by(stp) {
                for cz in (v[1]..=v[3]).step_by(stp) {
                    for st in ow.structures.starts_in_chunk(&ow.dim, cx, cz) {
                        let key = ow.structures.key_of(&st).to_string();
                        if !key.contains(&want) || !seen.insert((st.structure, st.chunk)) {
                            continue;
                        }
                        let bbs: Vec<_> = st.pieces.iter().map(|p| p.core().bb).collect();
                        let mut over = vec![];
                        for i in 0..bbs.len() {
                            for j in i + 1..bbs.len() {
                                let (p, q) = (&bbs[i], &bbs[j]);
                                let contains = |a: &karo_server::worldgen::structure::BB, b: &karo_server::worldgen::structure::BB| a.x0 <= b.x0 && a.y0 <= b.y0 && a.z0 <= b.z0 && a.x1 >= b.x1 && a.y1 >= b.y1 && a.z1 >= b.z1;
                                if p.intersects(q) && !contains(p, q) && !contains(q, p) {
                                    over.push((i, j));
                                }
                            }
                        }
                        println!("{key} {:?} 部品 {} 重なり {} {:?}", st.chunk, bbs.len(), over.len(), over.iter().take(3).map(|&(i, j)| (bbs[i], bbs[j])).collect::<Vec<_>>());
                    }
                }
            }
        }
        "starts" => {
            // 構造物の始まり: starts 種 cx0 cz0 cx1 cz1（KARO_DIM で次元）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let v: Vec<i32> = a[3..7].iter().map(|x| x.parse().unwrap()).collect();
            let mut seen = std::collections::HashSet::new();
            // 8 つ目の引数は間引き（starts_in_chunk はまわり 8 チャンクの始まりも返すので 16 まで）
            let stp: usize = a.get(7).and_then(|x| x.parse().ok()).unwrap_or(1);
            for cx in (v[0]..=v[2]).step_by(stp) {
                for cz in (v[1]..=v[3]).step_by(stp) {
                    for st in ow.structures.starts_in_chunk(&ow.dim, cx, cz) {
                        if seen.insert((st.structure, st.chunk)) {
                            println!("{} チャンク {:?} 箱 {:?} 部品 {}", ow.structures.key_of(&st), st.chunk, st.bb, st.pieces.len());
                        }
                    }
                }
            }
        }
        "startsf" => {
            // 構造物の始まりと部品の名前（Random の配置だけ・名前で絞る）: startsf <種> <cx0> <cz0> <cx1> <cz1> [名前の一部]
            let seed: i64 = a[2].parse().unwrap();
            let v: Vec<i32> = a[3..7].iter().map(|s| s.parse().unwrap()).collect();
            let ow = worldgen::Overworld::new(seed);
            for (k, c, pieces) in ow.structures.starts_in(&ow.dim, v[0], v[1], v[2], v[3], a.get(7).map(|s| s.as_str())) {
                if a.get(7).is_some_and(|w| !k.contains(w.as_str())) {
                    continue;
                }
                println!("{k} {} {} 部品{} {}", c.0, c.1, pieces.len(), pieces.iter().take(3).cloned().collect::<Vec<_>>().join(" "));
            }
        }
        "strongholds" => {
            // 要塞の場所（ポータルの部屋の枠の真ん中）
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new(seed);
            let t = std::time::Instant::now();
            let list = ow.structures.strongholds(&ow.dim);
            println!("{} 個（{:?}）", list.len(), t.elapsed());
            let starts = ow.structures.ring_starts();
            for (i, (p, c)) in list.iter().take(a.get(3).and_then(|v| v.parse().ok()).unwrap_or(10)).enumerate() {
                println!("枠 {} {} {} ・始まりのチャンク {:?}（ブロック {} {}）・寄せる前 {:?}", p[0], p[1], p[2], c, c.0 * 16, c.1 * 16, starts.get(i));
            }
        }
        "jcmp" => {
            // Java 版のサーバーが作ったチャンク（scripts/anvil_dump.py の出力）と、ブロックごとに比べる。KARO_DIM で次元
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let mut cache = worldgen::pool::ProtoCache::new(256);
            let text = std::fs::read_to_string(&a[3]).unwrap();
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(1000);
            let solid = |n: &str| !(n.ends_with(":air") || n.ends_with("cave_air") || n.ends_with("void_air") || n.contains("water") || n.contains("lava"));
            let (mut all, mut exact, mut same_name, mut s_all, mut s_same) = (0u64, 0u64, 0u64, 0u64, 0u64);
            let mut conf: HashMap<(String, String), u64> = HashMap::new();
            let mut cnt_j: HashMap<String, u64> = HashMap::new();
            let mut cnt_k: HashMap<String, u64> = HashMap::new();
            let mut n = 0;
            for line in text.lines().take(max) {
                let mut it = line.split(' ');
                let (cx, cz): (i32, i32) = (it.next().unwrap().parse().unwrap(), it.next().unwrap().parse().unwrap());
                let names: Vec<&str> = it.next().unwrap().split('|').collect();
                let hex = it.next().unwrap();
                let col: Vec<u16> = (0..hex.len() / 4).map(|i| u16::from_str_radix(&format!("{}{}", &hex[i * 4 + 2..i * 4 + 4], &hex[i * 4..i * 4 + 2]), 16).unwrap()).collect();
                let g = worldgen::pool::generate(&ow, &mut cache, cx, cz);
                let h = g.height as usize;
                if col.len() != 256 * h {
                    eprintln!("高さが違う {} != {}", col.len(), 256 * h);
                    return;
                }
                n += 1;
                if std::env::var("JCMP_BE").is_ok() {
                    for (p, be) in &g.block_entities {
                        println!("  BE {} {} {} {:?}", p[0], p[1], p[2], be);
                    }
                }
                if let Ok(show) = std::env::var("JCMP_SHOW") {
                    // 1 つ目のチャンクで、名前に show を含むブロックの位置 (x,y,z) を両方出す
                    let pos = |f: &dyn Fn(usize) -> bool| -> Vec<(usize, usize, usize)> { (0..col.len()).filter(|&i| f(i)).map(|i| ((i / h) / 16, i % h, (i / h) % 16)).collect() };
                    let jp = pos(&|i| names[col[i] as usize].contains(show.as_str()));
                    if jp.is_empty() {
                        continue;
                    }
                    let kp = pos(&|i| ow.reg.get(g.blocks[i]).name.contains(show.as_str()));
                    println!("チャンク {cx},{cz}\n  Java {jp:?}\n  karo {kp:?}");
                    return;
                }
                for i in 0..col.len() {
                    let j = names[col[i] as usize];
                    let k = ow.reg.get(g.blocks[i]);
                    let ks = if k.props.is_empty() { k.name.clone() } else { format!("{}[{}]", k.name, k.props.iter().map(|(a, b)| format!("{a}={b}")).collect::<Vec<_>>().join(",")) };
                    let jn = j.split('[').next().unwrap();
                    let jn = if jn == "minecraft:cave_air" || jn == "minecraft:void_air" { "minecraft:air" } else { jn };
                    all += 1;
                    if j == ks {
                        exact += 1;
                    }
                    let kn = if k.name == "minecraft:cave_air" { "minecraft:air" } else { k.name.as_str() };
                    // JCMP_DIFF=名前の一部（, 区切り）: どちらかの名前が当てはまる違う所を出す
                    if let Ok(d) = std::env::var("JCMP_DIFF") {
                        if j != ks && d.split(',').any(|w| j.contains(w) || ks.contains(w)) {
                            let (x, y, z) = ((i / h) / 16, i % h, (i / h) % 16);
                            println!("  違い {} {} {}  Java {}  karo {}", cx * 16 + x as i32, y as i32 + g.min_y, cz * 16 + z as i32, j.trim_start_matches("minecraft:"), ks.trim_start_matches("minecraft:"));
                        }
                    }
                    if jn == kn {
                        same_name += 1;
                    } else {
                        *conf.entry((jn.to_string(), kn.to_string())).or_default() += 1;
                    }
                    *cnt_j.entry(jn.to_string()).or_default() += 1;
                    *cnt_k.entry(kn.to_string()).or_default() += 1;
                    let (sj, sk) = (solid(jn), solid(&k.name));
                    if sj || sk {
                        s_all += 1;
                        if sj == sk {
                            s_same += 1;
                        }
                    }
                }
            }
            println!("Java と比べ: チャンク {n}・ブロック {all}");
            println!("  状態まで同じ {:.2}%・名前が同じ {:.2}%・岩か空か（どちらかが岩の所）同じ {:.2}%", exact as f64 * 100.0 / all.max(1) as f64, same_name as f64 * 100.0 / all.max(1) as f64, s_same as f64 * 100.0 / s_all.max(1) as f64);
            let mut c: Vec<_> = conf.into_iter().collect();
            c.sort_by(|a, b| b.1.cmp(&a.1));
            println!("  違いの多い組(Java→karo): {}", c.iter().take(25).map(|((a, b), n)| format!("{}→{}:{n}", a.trim_start_matches("minecraft:"), b.trim_start_matches("minecraft:"))).collect::<Vec<_>>().join(" "));
            let mut keys: Vec<&String> = cnt_j.keys().chain(cnt_k.keys()).collect();
            keys.sort();
            keys.dedup();
            let mut rows: Vec<(String, u64, u64)> = keys.iter().map(|k| ((*k).clone(), cnt_j.get(*k).copied().unwrap_or(0), cnt_k.get(*k).copied().unwrap_or(0))).collect();
            rows.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)));
            println!("  数(1 チャンクあたり Java／karo): {}", rows.iter().filter(|(k, _, _)| std::env::var("JCMP_ONLY").map(|o| o.split(',').any(|w| k.contains(w))).unwrap_or(true)).take(40).map(|(k, a, b)| format!("{} {:.1}/{:.1}", k.trim_start_matches("minecraft:"), *a as f64 / n.max(1) as f64, *b as f64 / n.max(1) as f64)).collect::<Vec<_>>().join("  "));
        }
        "compare" => {
            let seed: i64 = a[2].parse().unwrap();
            let max: usize = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(100000);
            let chunks = read_bds(std::path::Path::new(&a[3]), max, true);
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let names = bedrock_biome_names();
            let bn = |id: u32| names.get(&id).cloned().unwrap_or(id.to_string());
            let (mut sb, mut sk) = (Stats::default(), Stats::default());
            let mut cache = worldgen::pool::ProtoCache::new(256);
            let (mut cols, mut same_h, mut near_h, mut same_b, mut absdiff) = (0u64, 0u64, 0u64, 0u64, 0i64);
            let mut same_b3 = 0u64;
            let mut all_b3 = 0u64;
            // ブロックごとの「岩か・空か」の一致（ネザー・エンドの地形の比べ）
            let (mut same_s, mut all_s, mut only_b, mut only_k) = (0u64, 0u64, 0u64, 0u64);
            let mut bconf: HashMap<(String, String), u64> = HashMap::new();
            let t = Instant::now();
            for (&(x, z), b) in &chunks {
                let g = worldgen::pool::generate(&ow, &mut cache, x, z);
                let k = to_bchunk(&ow, &g);
                sb.add(b, &bn);
                sk.add(&k, &bn);
                for c in 0..256 {
                    let base = c * 384;
                    let solid = |ch: &BChunk, i: usize| {
                        let n = &ch.names[ch.col[i] as usize];
                        !(n.ends_with(":air") || n.contains("water") || n.contains("lava") || n.is_empty())
                    };
                    for yi in 0..384 {
                        let (sb_, sk_) = (solid(b, base + yi), solid(&k, base + yi));
                        if sb_ || sk_ {
                            all_s += 1;
                            if sb_ == sk_ {
                                same_s += 1;
                            } else if sb_ {
                                only_b += 1;
                            } else {
                                only_k += 1;
                            }
                        }
                    }
                    let th = |ch: &BChunk| (0..384).rev().find(|&yi| is_terrain(&ch.names[ch.col[base + yi] as usize])).map(|v| v as i32 - 64).unwrap_or(-65);
                    let (hb, hk) = (th(b), th(&k));
                    cols += 1;
                    if hb == hk {
                        same_h += 1;
                    }
                    if (hb - hk).abs() <= 2 {
                        near_h += 1;
                    }
                    absdiff += (hb - hk).abs() as i64;
                    if !b.biomes.is_empty() && hb > -65 {
                        let (x1, x2) = (bn(b.biomes[base + (hb + 64) as usize]), bn(k.biomes[base + (hb + 64) as usize]));
                        if x1 == x2 {
                            same_b += 1;
                        } else {
                            *bconf.entry((x1, x2)).or_default() += 1;
                        }
                        for yi in (0..384).step_by(4) {
                            all_b3 += 1;
                            if b.biomes[base + yi] == k.biomes[base + yi] {
                                same_b3 += 1;
                            }
                        }
                    }
                }
            }
            eprintln!("作るのに {:?}", t.elapsed());
            sb.print("BDS");
            sk.print("karo-server");
            println!("== 柱ごとの比べ（{cols} 本）");
            println!("  地形の高さ: 同じ {:.1}%・±2 以内 {:.1}%・差の平均 {:.2}", same_h as f64 * 100.0 / cols as f64, near_h as f64 * 100.0 / cols as f64, absdiff as f64 / cols as f64);
            println!("  地表のバイオーム: 同じ {:.1}%", same_b as f64 * 100.0 / cols as f64);
            println!("  岩か空か（どちらかが岩の所 {all_s}）: 同じ {:.1}%・BDS だけ岩 {:.1}%・karo だけ岩 {:.1}%", same_s as f64 * 100.0 / all_s.max(1) as f64, only_b as f64 * 100.0 / all_s.max(1) as f64, only_k as f64 * 100.0 / all_s.max(1) as f64);
            println!("  バイオーム(全部の高さ 4 ごと): 同じ {:.1}%", same_b3 as f64 * 100.0 / all_b3.max(1) as f64);
            let mut c: Vec<_> = bconf.into_iter().collect();
            c.sort_by(|a, b| b.1.cmp(&a.1));
            println!("  違いの多い組(BDS→karo): {}", c.iter().take(20).map(|((a, b), n)| format!("{a}→{b}:{n}")).collect::<Vec<_>>().join(" "));
        }
        "map" => {
            let seed: i64 = a[2].parse().unwrap();
            let cx: i32 = a[3].parse().unwrap();
            let cz: i32 = a[4].parse().unwrap();
            let n: i32 = a[5].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let w = (n * 16) as usize;
            let mut img = vec![0u8; w * w * 3];
            for i in 0..n {
                for j in 0..n {
                    let p = ow.proto(cx + i, cz + j);
                    for x in 0..16usize {
                        for z in 0..16usize {
                            let h = p.surface_h[x * 16 + z] as i32 - 1;
                            let top = p.get(x, h, z);
                            let name = wb::to_bedrock(ow.reg.get(top)).0;
                            let (r, g, b) = wb::map_color(&name, h);
                            let px = (i as usize * 16 + x) + (j as usize * 16 + z) * w;
                            img[px * 3..px * 3 + 3].copy_from_slice(&[r, g, b]);
                        }
                    }
                }
            }
            let mut out = format!("P6 {w} {w} 255\n").into_bytes();
            out.extend_from_slice(&img);
            std::fs::write(&a[6], out).unwrap();
        }
        // find <種> <Java のバイオーム名> [半径チャンク] [刻みチャンク]: 原点から外へ、そのバイオームを含むチャンクを探す（洞窟のバイオームも）
        "findbiome" => {
            let seed: i64 = a[2].parse().unwrap();
            let ow = worldgen::Overworld::new_dim(seed, dimk());
            let want = a[3].trim_start_matches("minecraft:");
            let Some(id) = ow.dim.biomes.names.iter().position(|n| n.trim_start_matches("minecraft:") == want) else {
                eprintln!("そのバイオームは無い: {want}");
                std::process::exit(1);
            };
            let rad: i32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(96);
            let step: i32 = a.get(5).and_then(|v| v.parse().ok()).unwrap_or(4);
            let mut found = 0;
            'outer: for r in 0..=rad / step {
                for i in -r..=r {
                    for (dx, dz) in [(i, -r), (i, r), (-r, i), (r, i)] {
                        if (dx.abs() == r && dz.abs() == r) && (dx, dz) != (i, -r) && (dx, dz) != (i, r) {
                            continue;
                        }
                        let p = ow.proto(dx * step, dz * step);
                        let n = p.biomes.iter().filter(|b| **b as usize == id).count();
                        if n > 0 {
                            let per = (p.height / 4) as usize;
                            let k = p.biomes.iter().position(|b| *b as usize == id).unwrap();
                            println!("チャンク {} {}（{} 区画・例 x={} y={} z={}）", dx * step, dz * step, n, dx * step * 16 + (k / per / 16) as i32, p.min_y + (k % per) as i32 * 4, dz * step * 16 + (k / per % 16) as i32);
                            found += 1;
                            if found >= 5 {
                                break 'outer;
                            }
                        }
                    }
                }
            }
            if found == 0 {
                println!("見つからない（半径 {rad} チャンク）");
            }
        }
        _ => {
            eprintln!("使い方は src/bin/karo-worldgen.rs の頭を見る");
            std::process::exit(2);
        }
    }
    let _ = ChunkPos { x: 0, z: 0, dim: 0 };
}
