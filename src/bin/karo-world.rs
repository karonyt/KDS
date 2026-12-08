//! karo-world: Bedrock のワールド（LevelDB）と KWF を行き来する。
//!   karo-world import <db> <out>      LevelDB → KWF（<db>/../level.dat も写す）
//!   karo-world export <world> <db>    KWF → LevelDB（新しいフォルダに作る。<db> が …/<名前>/db なら level.dat も。BDS へ戻す手順は PLAN.md）
//!   karo-world keys <db> / dump <db|kwf> <前置き|chunk:tag> [数] / leveldat <level.dat>   中身を調べる
//!   karo-world compare <db1> <db2>    2 つの LevelDB の中身（キーと値）が同じか
//!   karo-world diff <db1> <db2> [例の数]  意味で比べる（ブロック・ブロックエンティティ・エンティティの数・プレイヤー・地図。BDS で開いた後の確かめ）
//!   karo-world stat <world>
//!   karo-world biomes <world> [y]    地上のチャンクのバイオーム（Data3D）を数える
//! KARO_ONLY_PRESENT=1 のときは、手元にある .ldb だけを読む（一部だけ写した試験用）。

use karo_server::world::bedrock::{self, ChunkKey, ChunkPos};
use karo_server::world::kwf::{self, ImportWriter, Region};
use karo_server::world::leveldb::{DbFilter, DbIter, DbWriter, Manifest, table_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

type R<T> = Result<T, Box<dyn std::error::Error>>;

fn filter_for(db: &Path) -> DbFilter {
    if std::env::var("KARO_ONLY_PRESENT").is_ok() {
        let db = db.to_path_buf();
        let m = Manifest::load(&db).expect("manifest");
        let present: std::collections::HashSet<(Vec<u8>, Vec<u8>)> =
            m.files.iter().filter(|f| table_path(&db, f.number).exists()).map(|f| (f.smallest.clone(), f.largest.clone())).collect();
        DbFilter { file: Some(Box::new(move |s, l| present.contains(&(s.to_vec(), l.to_vec())))) }
    } else {
        DbFilter { file: None }
    }
}

fn import(db: &Path, out: &Path) -> R<()> {
    let t0 = Instant::now();
    let tmp = out.with_extension("importing");
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    let mut w = ImportWriter::create(&tmp)?;
    let mut nglobals = 0u64;
    let mut cur: Option<ChunkPos> = None;
    let mut recs: Vec<(ChunkKey, Vec<u8>)> = vec![];
    let mut seen = std::collections::HashSet::new();
    let (mut n, mut bytes) = (0u64, 0u64);
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        n += 1;
        bytes += (r.key.len() + r.value.len()) as u64;
        match bedrock::parse_chunk_key(&r.key) {
            Some(k) => {
                if cur != Some(k.pos) {
                    if let Some(p) = cur.take() {
                        w.add_chunk(p, &recs)?;
                        recs.clear();
                    }
                    if !seen.insert(k.pos) {
                        return Err(format!("チャンク {:?} のキーが離れて並んでいる", k.pos).into());
                    }
                    cur = Some(k.pos);
                }
                recs.push((k, r.value));
            }
            None => {
                // 独自の次元の名前と番号は karo-server も読む（<ワールド>/dims.json）
                if r.key == b"DimensionNameIdTable" {
                    karo_server::game::dim::save_table(&tmp, &karo_server::world::bds_export::dims_from_bds(&r.value));
                }
                w.add_global(&r.key, &r.value)?;
                nglobals += 1;
            }
        }
        if n % 1_000_000 == 0 {
            eprintln!("  {n} 件 {} MB {:.0}s", bytes >> 20, t0.elapsed().as_secs_f32());
        }
    }
    if let Some(p) = cur {
        w.add_chunk(p, &recs)?;
    }
    let (chunks, raw_sub) = (w.chunks, w.raw_subchunks);
    let meta = serde_json::json!({
        "format": "kwf", "version": 1,
        "source": db.display().to_string(),
        "records": n, "chunks": chunks, "globals": nglobals, "raw_subchunks": raw_sub,
    });
    let (regions, _) = w.finish(&meta)?;
    let np = karo_server::world::bds_players::extract(&tmp)?;
    eprintln!("取り込み: BDS のプレイヤー {np} 人の記録を {}/ に出した", karo_server::world::bds_players::DIR);
    if let Some(parent) = db.parent() {
        let ld = parent.join("level.dat");
        if ld.exists() {
            std::fs::copy(&ld, tmp.join("level.dat"))?;
        }
    }
    std::fs::rename(&tmp, out)?;
    eprintln!(
        "取り込み: 記録 {n}（{} MB）・チャンク {chunks}・リージョン {regions}・ほか {}・形を変えずに持ったサブチャンク {raw_sub}・{:.1}s",
        bytes >> 20,
        nglobals,
        t0.elapsed().as_secs_f32()
    );
    Ok(())
}

/// KWF の外に karo-server が書いたもの（LevelDB へ戻すときに globals へ混ぜる）。
/// <ワールド>/structures/<名前空間>/<名前>.mcstructure → structuretemplate_<名前空間>:<名前>
fn extra_globals(world: &Path) -> R<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut v = vec![];
    let root = world.join("structures");
    if let Ok(rd) = std::fs::read_dir(&root) {
        for ns in rd.flatten() {
            let Ok(files) = std::fs::read_dir(ns.path()) else { continue };
            for f in files.flatten() {
                let p = f.path();
                if p.extension().is_some_and(|x| x == "mcstructure") {
                    let name = format!("structuretemplate_{}:{}", ns.file_name().to_string_lossy(), p.file_stem().unwrap().to_string_lossy());
                    v.push((name.into_bytes(), std::fs::read(&p)?));
                }
            }
        }
    }
    v.sort();
    if !v.is_empty() {
        eprintln!("書き出し: ワールドの structures/ から {} 個を混ぜる", v.len());
    }
    Ok(v)
}

/// globals と、上書きする記録（同じキーなら上書きのほう。None はその記録を消す）をキーの順に混ぜる
struct Merged {
    r: kwf::GlobalsReader,
    head: Option<(Vec<u8>, Vec<u8>)>,
    extra: std::collections::VecDeque<(Vec<u8>, Option<Vec<u8>>)>,
}

impl Merged {
    fn new(mut r: kwf::GlobalsReader, extra: Vec<(Vec<u8>, Option<Vec<u8>>)>) -> Self {
        let head = r.next_entry().ok().flatten();
        Self { r, head, extra: extra.into() }
    }
    fn next_raw(&mut self) -> std::io::Result<Option<(Vec<u8>, Option<Vec<u8>>)>> {
        match (&self.head, self.extra.front()) {
            (None, None) => Ok(None),
            (Some(_), None) => {
                let h = self.head.take().map(|(k, v)| (k, Some(v)));
                self.head = self.r.next_entry()?;
                Ok(h)
            }
            (None, Some(_)) => Ok(self.extra.pop_front()),
            (Some((hk, _)), Some((ek, _))) => {
                if ek < hk {
                    Ok(self.extra.pop_front())
                } else if ek == hk {
                    self.head = self.r.next_entry()?;
                    Ok(self.extra.pop_front())
                } else {
                    let h = self.head.take().map(|(k, v)| (k, Some(v)));
                    self.head = self.r.next_entry()?;
                    Ok(h)
                }
            }
        }
    }
    fn next_entry(&mut self) -> std::io::Result<Option<(Vec<u8>, Vec<u8>)>> {
        loop {
            match self.next_raw()? {
                None => return Ok(None),
                Some((_, None)) => continue,
                Some((k, Some(v))) => return Ok(Some((k, v))),
            }
        }
    }
}

/// KWF → LevelDB。<db> の名前が db なら、親のフォルダ（BDS の worlds/<名前>）に level.dat と world_*_packs.json も書く。
/// karo-server が KWF の外に書いたもの（プレイヤー・地図・karo-state.json・0x32 のモブ・落ちている物）は
/// karo_server::world::bds_export で BDS の形に直して混ぜる。動いているサーバーの写し（/save hold の間に写したもの）から書く。
fn export(world: &Path, out: &Path) -> R<()> {
    let t0 = Instant::now();
    let mut ex = karo_server::world::bds_export::Exporter::prepare(world, extra_globals(world)?)?;
    eprintln!("書き出し: 準備 {:.1}s（上書き {} 件）", t0.elapsed().as_secs_f32(), ex.replace.len());
    if std::env::var_os("KARO_EXPORT_PREPARE_ONLY").is_some() {
        // 見積もり用: 準備（globals を 1 回なめる・プレイヤー・状態）だけで止める。何も書かない
        for n in &ex.notes {
            eprintln!("  注意: {n}");
        }
        return Ok(());
    }
    // チャンクの記録の並びと、ほかの記録の並び（どちらもキーの順）を混ぜて書く。
    let replace: Vec<(Vec<u8>, Option<Vec<u8>>)> = std::mem::take(&mut ex.replace).into_iter().collect();
    let mut globals = Merged::new(kwf::GlobalsReader::open(world)?, replace);
    let mut g = globals.next_entry()?;
    let mut units: Vec<(Vec<u8>, ChunkPos)> = vec![];
    for (dim, rx, rz) in kwf::list_regions(world)? {
        let reg = Region::open(&kwf::region_path(world, dim, rx, rz))?;
        for (lx, lz) in reg.present() {
            let p = ChunkPos { x: rx * 32 + lx, z: rz * 32 + lz, dim };
            units.push((p.order_key(), p));
        }
    }
    units.sort_by(|a, b| a.0.cmp(&b.0));
    let tmp = out.with_extension("exporting");
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    let mut w = DbWriter::create(&tmp)?;
    let mut cache: HashMap<(i32, i32, i32), Region> = HashMap::new();
    let mut n = 0u64;
    for (_, p) in units {
        let (rx, rz) = p.region();
        let key = (p.dim, rx, rz);
        if !cache.contains_key(&key) {
            if cache.len() >= 256 {
                cache.clear();
            }
            cache.insert(key, Region::open(&kwf::region_path(world, p.dim, rx, rz))?);
        }
        let reg = cache.get_mut(&key).unwrap();
        let c = reg.read(p)?.ok_or("チャンクが消えた")?;
        let mut kv = vec![];
        for e in &c.entries {
            let v = kwf::entry_value(e, &reg.states)?;
            // 古い形のエンティティ（karo-server のモブ）は actorprefix・digp へ移す
            if e.tag == karo_server::world::bds_export::TAG_LEGACY_ENTITY && e.sub.is_none() {
                ex.chunk_entities(p, &v);
                continue;
            }
            let k = ChunkKey { pos: p, tag: e.tag, sub: e.sub }.bytes();
            kv.push((k, v));
        }
        kv.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in kv {
            while let Some((gk, gv)) = g.as_ref().filter(|(gk, _)| *gk < k) {
                w.add(gk, gv)?;
                n += 1;
                g = globals.next_entry()?;
            }
            w.add(&k, &v)?;
            n += 1;
        }
    }
    while let Some((gk, gv)) = g {
        w.add(&gk, &gv)?;
        n += 1;
        g = globals.next_entry()?;
    }
    let over = ex.overlay();
    w.overlay(&over)?;
    let files = w.finish()?;
    std::fs::rename(&tmp, out)?;
    if out.file_name().is_some_and(|f| f == "db") {
        if let Some(dir) = out.parent() {
            if let Some(ld) = &ex.level_dat {
                karo_server::world::leveldb::write_synced(&dir.join("level.dat"), ld)?;
            }
            for f in ["world_behavior_packs.json", "world_resource_packs.json"] {
                if world.join(f).exists() {
                    std::fs::copy(world.join(f), dir.join(f))?;
                }
            }
        }
    } else {
        eprintln!("書き出し: <db> の名前が db でないので level.dat は書かない");
    }
    let c = &ex.counts;
    eprintln!(
        "書き出し: 記録 {n}＋重ね {}・ファイル {files}・{:.1}s。エンティティ {}（チャンク {}・落ちている物など {}）・プレイヤー 新 {} 合わせた {} 飛ばした {}（読み直しで変わる {}）・地図 {}・tickingarea {}・objective {}・動的プロパティ {}",
        over.len(),
        t0.elapsed().as_secs_f32(),
        c.entities,
        c.entity_chunks,
        c.ground,
        c.players_new,
        c.players_merged,
        c.players_skipped,
        c.lossy_players,
        c.maps,
        c.ticking_areas,
        c.objectives,
        c.dynprops
    );
    if c.taken_removed > 0 {
        eprintln!("書き出し: karo-server が取り込んだ BDS の絵画・結び目の元の記録 {} 件を消した", c.taken_removed);
    }
    for note in &ex.notes {
        eprintln!("  注意: {note}");
    }
    Ok(())
}

fn compare(a: &Path, b: &Path) -> R<()> {
    let mut ia = DbIter::open(a, filter_for(a))?;
    let mut ib = DbIter::open(b, DbFilter { file: None })?;
    let mut n = 0u64;
    loop {
        match (ia.next().transpose()?, ib.next().transpose()?) {
            (None, None) => break,
            (Some(x), Some(y)) => {
                if x.key != y.key || x.value != y.value {
                    return Err(format!("{n} 件目で違う: {:02x?} / {:02x?}", &x.key, &y.key).into());
                }
            }
            (x, y) => return Err(format!("{n} 件目で片方だけ終わった: {} / {}", x.is_some(), y.is_some()).into()),
        }
        n += 1;
    }
    eprintln!("同じ: {n} 件");
    Ok(())
}

/// ldb-check（goleveldb）と同じ形のハッシュ。
fn hash(db: &Path) -> R<()> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let mut n = 0u64;
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        h.update((r.key.len() as u32).to_le_bytes());
        h.update(&r.key);
        h.update((r.value.len() as u32).to_le_bytes());
        h.update(&r.value);
        n += 1;
    }
    let d: Vec<String> = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    println!("{n} {}", d.concat());
    Ok(())
}

/// LevelDB のチャンク以外のキーを種類ごとに数え、チャンクの記録は tag ごとに数える。
fn keys(db: &Path) -> R<()> {
    let mut fam: std::collections::BTreeMap<String, (u64, u64)> = Default::default();
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        let f = match bedrock::parse_chunk_key(&r.key) {
            Some(k) => format!("chunk dim{} tag 0x{:02x}", k.pos.dim, k.tag),
            None => karo_server::world::bds_export::key_family(&r.key),
        };
        let e = fam.entry(f).or_default();
        e.0 += 1;
        e.1 += r.value.len() as u64;
    }
    for (f, (n, b)) in fam {
        println!("{n:9} {b:12} {f}");
    }
    Ok(())
}

/// キーが前置き（文字。chunk:tag と書けばチャンクのその tag）で始まる記録を、NBT として読めれば中身を出す。
fn dump(db: &Path, prefix: &str, max: usize) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let tag = prefix.strip_prefix("chunk:").and_then(|t| u8::from_str_radix(t.trim_start_matches("0x"), 16).ok());
    let mut n = 0;
    // KWF のフォルダなら globals.kwg を読む
    let it: Box<dyn Iterator<Item = std::io::Result<karo_server::world::leveldb::Record>>> = if db.join("kwf.json").exists() {
        let mut g = kwf::GlobalsReader::open(db)?;
        Box::new(std::iter::from_fn(move || g.next_entry().transpose().map(|r| r.map(|(key, value)| karo_server::world::leveldb::Record { key, value, seq: 0, kind: 1 }))))
    } else {
        Box::new(DbIter::open(db, filter_for(db))?)
    };
    for r in it {
        let r = r?;
        let hit = match tag {
            Some(t) => bedrock::parse_chunk_key(&r.key).is_some_and(|k| k.tag == t),
            None => bedrock::parse_chunk_key(&r.key).is_none() && r.key.starts_with(prefix.as_bytes()),
        };
        if !hit {
            continue;
        }
        let kshow: String = r.key.iter().map(|&b| if b.is_ascii_graphic() { (b as char).to_string() } else { format!("\\x{b:02x}") }).collect();
        println!("== {kshow} ({} bytes)", r.value.len());
        let mut rd = Reader::new(&r.value);
        let mut any = false;
        while rd.remaining() > 0 {
            match nbt::read_root(&mut rd, Enc::LittleEndian) {
                Ok((_, v)) => {
                    any = true;
                    let t = karo_server::world::bds_export::nbt_text(&v);
                    println!("  {}", if t.len() > 4000 && std::env::var_os("KARO_DUMP_FULL").is_none() { format!("{}…", &t[..t.char_indices().nth(4000).map(|x| x.0).unwrap_or(t.len())]) } else { t });
                }
                Err(_) => break,
            }
        }
        if !any {
            println!("  {:02x?}", &r.value[..r.value.len().min(64)]);
        }
        n += 1;
        if n >= max {
            break;
        }
    }
    Ok(())
}

/// 表に無いブロック状態を数える（ゲームでは近いもの・石に置き換わる）。
fn unknown(world: &Path) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let mut blocks = karo_server::data::Blocks::load();
    // ワールドに world_behavior_packs.json があれば、行動パックの独自ブロックも表に足す（KARO_ROOT・KARO_BP_DIRS で探す）
    let root = std::path::PathBuf::from(std::env::var("KARO_ROOT").unwrap_or_else(|_| ".".into()));
    karo_server::game::addon::init(&root, Some(world));
    if let Some(a) = karo_server::game::addon::get() {
        a.add_states(&mut blocks);
    }
    let mut by_name: HashMap<String, (u64, bool)> = HashMap::new();
    let mut total = 0u64;
    let mut addon_ok = 0u64;
    for (d, x, z) in kwf::list_regions(world)? {
        let r = Region::open(&kwf::region_path(world, d, x, z))?;
        for b in &r.states.list {
            total += 1;
            let c = nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian)?;
            let name = c.str("name").unwrap_or("").to_string();
            let st = c.compound("states").cloned().unwrap_or_default();
            if !name.starts_with("minecraft:") && blocks.find(&name, &st).is_some() {
                addon_ok += 1;
            }
            if !name.starts_with("minecraft:") && blocks.find(&name, &st).is_none() {
                let e = by_name.entry(name.clone()).or_insert((0, blocks.default_of(&name).is_some()));
                e.0 += 1;
            }
        }
    }
    let mut v: Vec<_> = by_name.into_iter().collect();
    v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    println!("状態表 {total} のうち、行動パックのブロックとして引けたもの {addon_ok}");
    println!("状態表 {total} のうち、クライアントが知らない（アドオンの）ブロック {} 種。ゲームでは石に置き換わる", v.len());
    for (n, (c, has_default)) in v.iter().take(40) {
        let _ = has_default;
        println!("{c:6} {n}");
    }
    Ok(())
}

fn block(world: &Path, x: i32, y: i32, z: i32) -> R<()> {
    let blocks = karo_server::data::Blocks::load();
    let air = blocks.default_of("minecraft:air").unwrap().network_hash;
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    match w.block_at([x, y, z], &blocks, air, stone) {
        Some(h) => println!("{x} {y} {z}: {}", w.describe(h)),
        None => println!("{x} {y} {z}: チャンクが無い"),
    }
    Ok(())
}

/// 地上のチャンクの真ん中（y）のバイオーム（Data3D）を数え、バイオームごとに最初の 3 チャンクを出す（自然湧きの試験の場所探し）
fn biomes(world: &Path, y: i32) -> R<()> {
    let blocks = karo_server::data::Blocks::load();
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    let mut seen: std::collections::BTreeMap<u32, (usize, Vec<(i32, i32)>)> = Default::default();
    let mut none = 0;
    for &(d, rx, rz) in &kwf::list_regions(world)? {
        if d != 0 {
            continue;
        }
        let r = Region::open(&kwf::region_path(world, d, rx, rz))?;
        for (lx, lz) in r.present() {
            let (cx, cz) = (rx * 32 + lx, rz * 32 + lz);
            let Some(raw) = w.raw_record(cx, cz, bedrock::TAG_DATA3D, &blocks, stone) else {
                none += 1;
                continue;
            };
            if let Some(b) = karo_server::game::mobs::spawn::biome_in_data3d(&raw, [cx * 16 + 8, y, cz * 16 + 8]) {
                let e = seen.entry(b).or_default();
                e.0 += 1;
                // KARO_BIOME=番号 なら、そのバイオームのチャンクを全部出す
                if std::env::var("KARO_BIOME").ok().and_then(|v| v.parse::<u32>().ok()) == Some(b) {
                    println!("{} {}", cx * 16 + 8, cz * 16 + 8);
                }
                if e.1.len() < 3 {
                    e.1.push((cx * 16 + 8, cz * 16 + 8));
                }
            }
        }
    }
    for (b, (n, at)) in seen {
        println!("バイオーム {b}: {n} チャンク 例 {at:?}");
    }
    println!("Data3D の無いチャンク {none}");
    Ok(())
}

/// 要塞（エンドポータルの枠）を探して <ワールド>/strongholds.json に書く（エンダーアイが飛ぶ先。mobs/eye.rs）。
/// 状態表に end_portal_frame があるリージョンだけ、チャンクを y -64〜100 で見る。近い枠（32 以内）を 1 つにまとめ、真ん中を書く。
fn strongholds(world: &Path) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let blocks = karo_server::data::Blocks::load();
    let air = blocks.default_of("minecraft:air").unwrap().network_hash;
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let frames: std::collections::HashSet<u32> = blocks.states.iter().filter(|b| b.name == "minecraft:end_portal_frame").map(|b| b.network_hash).collect();
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    let mut found: Vec<[i32; 3]> = vec![];
    let mut scanned = 0;
    for &(d, rx, rz) in &kwf::list_regions(world)? {
        if d != 0 {
            continue;
        }
        let r = Region::open(&kwf::region_path(world, d, rx, rz))?;
        let has = r.states.list.iter().any(|b| nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok().is_some_and(|c| c.str("name") == Some("minecraft:end_portal_frame")));
        if !has {
            continue;
        }
        scanned += 1;
        for (lx, lz) in r.present() {
            let (cx, cz) = (rx * 32 + lx, rz * 32 + lz);
            for y in -64..100 {
                for x in 0..16 {
                    for z in 0..16 {
                        let p = [cx * 16 + x, y, cz * 16 + z];
                        if w.block_at(p, &blocks, air, stone).is_some_and(|h| frames.contains(&h)) {
                            found.push(p);
                        }
                    }
                }
            }
        }
    }
    // まとめる
    let mut groups: Vec<Vec<[i32; 3]>> = vec![];
    for p in found {
        match groups.iter_mut().find(|g| g.iter().any(|q| (q[0] - p[0]).abs() <= 32 && (q[2] - p[2]).abs() <= 32 && (q[1] - p[1]).abs() <= 32)) {
            Some(g) => g.push(p),
            None => groups.push(vec![p]),
        }
    }
    let list: Vec<[i32; 3]> = groups.iter().map(|g| {
        let n = g.len() as i32;
        [g.iter().map(|p| p[0]).sum::<i32>() / n, g.iter().map(|p| p[1]).sum::<i32>() / n, g.iter().map(|p| p[2]).sum::<i32>() / n]
    }).collect();
    let json = format!("[{}]\n", list.iter().map(|p| format!("[{},{},{}]", p[0], p[1], p[2])).collect::<Vec<_>>().join(","));
    std::fs::write(world.join("strongholds.json"), &json)?;
    println!("枠のあるリージョン {scanned} 個を見た。要塞 {} 個: {}", list.len(), json.trim());
    Ok(())
}

fn stat(world: &Path) -> R<()> {
    let regions = kwf::list_regions(world)?;
    let (mut chunks, mut states) = (0, 0);
    for &(d, x, z) in &regions {
        let r = Region::open(&kwf::region_path(world, d, x, z))?;
        chunks += r.present().len();
        states += r.states.list.len();
    }
    println!("リージョン {} チャンク {chunks} 状態表 {states}", regions.len());
    println!("{}", std::fs::read_to_string(world.join("kwf.json"))?);
    Ok(())
}

fn main() -> R<()> {
    let a: Vec<String> = std::env::args().collect();
    let p = |i: usize| PathBuf::from(a.get(i).cloned().unwrap_or_default());
    match a.get(1).map(String::as_str) {
        Some("import") => import(&p(2), &p(3)),
        Some("export") => export(&p(2), &p(3)),
        Some("compare") => compare(&p(2), &p(3)),
        Some("stat") => stat(&p(2)),
        Some("strongholds") => strongholds(&p(2)),
        Some("biomes") => biomes(&p(2), a.get(3).and_then(|v| v.parse().ok()).unwrap_or(64)),
        Some("hash") => hash(&p(2)),
        Some("keys") => keys(&p(2)),
        Some("diff") => {
            let ok = karo_server::world::bds_export::diff(&p(2), &p(3), a.get(4).and_then(|v| v.parse().ok()).unwrap_or(5))?;
            println!("{}", if ok { "OK: ブロック・ブロックエンティティ・プレイヤー・地図が残っている" } else { "NG: 違いがある" });
            Ok(())
        }
        Some("leveldat") => {
            // level.dat（8 バイトの頭 + LittleEndian NBT）を 1 行で出す
            use karo_server::proto::io::Reader;
            let b = std::fs::read(p(2))?;
            let c = karo_server::proto::nbt::read_compound(&mut Reader::new(&b[8..]), karo_server::proto::nbt::Enc::LittleEndian)?;
            println!("{:02x?}", &b[..8]);
            println!("{}", karo_server::world::bds_export::nbt_text(&karo_server::proto::nbt::Value::Compound(c)));
            Ok(())
        }
        Some("dump") => dump(&p(2), a.get(3).map(String::as_str).unwrap_or(""), a.get(4).and_then(|v| v.parse().ok()).unwrap_or(5)),
        Some("unknown") => unknown(&p(2)),
        Some("block") => {
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            block(&p(2), n(3), n(4), n(5))
        }
        Some("names") => {
            // 標準入力の「-> 数字」（ブロックのハッシュ）を名前と状態に直す（gt-join の rs モードの出力を読むため）
            use std::io::BufRead;
            let b = karo_server::data::Blocks::load();
            for line in std::io::stdin().lock().lines() {
                let line = line?;
                let out = match line.rsplit_once("-> ") {
                    Some((head, tail)) => {
                        let (num, rest) = tail.split_once(' ').unwrap_or((tail, ""));
                        match num.parse::<u32>().ok().and_then(|h| b.by_hash(h)) {
                            Some(s) => {
                                let st: Vec<String> = s.states.0.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
                                format!("{head}-> {} [{}] {rest}", s.name.trim_start_matches("minecraft:"), st.join(","))
                            }
                            None => line.clone(),
                        }
                    }
                    None => line.clone(),
                };
                println!("{out}");
            }
            Ok(())
        }
        Some("hashof") => {
            let b = karo_server::data::Blocks::load();
            println!("{}", b.default_of(&a[2]).map(|s| s.network_hash).unwrap_or(0));
            Ok(())
        }
        _ => {
            eprintln!("使い方: karo-world import <db> <out> | export <world> <db> | compare <db1> <db2> | stat <world>");
            std::process::exit(2)
        }
    }
}
