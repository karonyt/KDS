//! karo-world: Bedrock のワールド（LevelDB）と KWF を行き来する。
//!   karo-world import <db> <out>      LevelDB → KWF（<db>/../level.dat も写す）
//!   karo-world export <world> <db>    KWF → LevelDB（新しいフォルダに作る。<db> が …/<名前>/db なら level.dat も。BDS へ戻す手順は PLAN.md）
//!   karo-world keys <db> / dump <db|kwf> <前置き|chunk:tag> [数] / leveldat <level.dat>   中身を調べる
//!   karo-world compare <db1> <db2>    2 つの LevelDB の中身（キーと値）が同じか
//!   karo-world diff <db1> <db2> [例の数]  意味で比べる（ブロック・ブロックエンティティ・エンティティの数・プレイヤー・地図。BDS で開いた後の確かめ）
//!   karo-world stat <world>
//!   karo-world check <world>         壊れていないか（全チャンクの CRC・globals・状態の JSON・プレイヤーと地図の NBT・残った一時ファイル）
//!   karo-world hollow <world>        地形の無いチャンク（ブロックエンティティだけ等。地形生成で作り直される）の数と位置
//!   karo-world biomes <world> [y]    地上のチャンクのバイオーム（Data3D）を数える
//!   karo-world reset <world> [種]    資源ワールドの作り直し: 地形・プレイヤー・スコアボードを捨て、新しい種で空の KWF にする。
//!                                    level.dat（ゲームルール・出現地点）・パックの一覧・バイオームの番号・ゲームルールは残す。
//!                                    前のワールドは <world>.prev-reset に 1 世代だけ残す。サーバーを止めてから使う。種を省くと乱数。
//!   karo-world subset <db> <out-db> <次元> <cx0> <cz0> <cx1> <cz1>   その次元のチャンクの範囲（両端を含む）と、チャンク以外の記録だけを
//!                                    新しい LevelDB に写す（BDS と KDS を同じ一部の地形で比べる試験用。ほかのチャンクは捨てる）
//!   karo-world subset-multi <db> <次元> <計画> <出す所>   計画の 1 行「名前 cx0 cz0 cx1 cz1」ごとに <出す所>/<名前>/db を作る（同じ名前の行は
//!                                    1 つの db にまとめる）。1 回読むだけで全部に分ける。チャンク以外は BDS が開くのに要る小さな記録だけ写す
//!                                    （エンティティ・プレイヤー・地図・村は捨てる。12/19 要塞の湧き場所を BDS で数えるため）
//!   karo-world bes <world> <cx> <cz>   チャンクのブロックエンティティ（KWF）
//!   karo-world rawtag <db> <次元> <tag> [cx,cz ...] [数]   チャンクのその tag の記録を 16 進で（KDS の知らない tag を見る）
//! KARO_ONLY_PRESENT=1 のときは、手元にある .ldb だけを読む（一部だけ写した試験用）。

use karo_server::world::bedrock::{self, ChunkKey, ChunkPos};
use karo_server::world::kwf::{self, ImportWriter, Region};
use karo_server::world::leveldb::{DbFilter, DbIter, DbWriter, Manifest, table_path};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

type R<T> = Result<T, Box<dyn std::error::Error>>;

/// 資源ワールドの作り直し（BDS の資源サーバーのリセット＝ db を消して RandomSeed を書き換える、と同じことを KWF で）
fn reset(world: &Path, seed: Option<&str>) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc, Value};
    if !kwf::is_world(world) {
        return Err(format!("KWF のワールドではない（kwf.json が無い）: {}", world.display()).into());
    }
    for n in ["save-journal.json"] {
        if world.join(n).exists() {
            return Err(format!("書きかけの保存が残っている（{n}）。サーバーを起こして止めてからやり直す").into());
        }
    }
    let seed: i64 = match seed.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.parse().map_err(|_| format!("種が数字ではない: {s}"))?,
        None => {
            let mut b = [0u8; 8];
            std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))?;
            i64::from_le_bytes(b)
        }
    };
    let ld = std::fs::read(world.join("level.dat"))?;
    let mut c = nbt::read_compound(&mut Reader::new(&ld[8..]), Enc::LittleEndian)?;
    let before = c.0.iter().find(|(k, _)| k == "RandomSeed").map(|(_, v)| format!("{v:?}")).unwrap_or_default();
    c.0.retain(|(k, _)| k != "RandomSeed");
    c.insert("RandomSeed", Value::Long(seed));
    let name = match c.0.iter().find(|(k, _)| k == "LevelName") {
        Some((_, Value::String(n))) => n.clone(),
        _ => "Bedrock level".to_string(),
    };
    let prev = world.with_extension("prev-reset");
    if prev.exists() {
        std::fs::remove_dir_all(&prev)?;
    }
    std::fs::rename(world, &prev)?;
    kwf::create_new(world, &name, seed, 0, 1)?;
    // level.dat: 前のものの RandomSeed だけ変える（頭の 4 バイト＝保存の版はそのまま）
    let body = nbt::to_bytes(Enc::LittleEndian, &c);
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&ld[..4]);
    out.extend_from_slice(&(body.len() as i32).to_le_bytes());
    out.extend_from_slice(&body);
    karo_server::world::leveldb::write_synced(&world.join("level.dat"), &out)?;
    let mut kept = vec![];
    for n in ["world_behavior_packs.json", "world_resource_packs.json", "world_behavior_pack_history.json", "world_resource_pack_history.json", "levelname.txt", karo_server::game::bp::biome::IDS_FILE] {
        if prev.join(n).is_file() {
            std::fs::copy(prev.join(n), world.join(n))?;
            kept.push(n);
        }
    }
    // ゲームルール・時刻・天気は残し、ワールドの中身に付く物（スコアボード・ティック領域・出現地点の上書き）は捨てる
    if let Ok(b) = std::fs::read(prev.join("karo-state.json")) {
        if let Ok(mut j) = serde_json::from_slice::<serde_json::Value>(&b) {
            if let Some(o) = j.as_object_mut() {
                o.insert("scoreboard".into(), serde_json::json!({ "display": {}, "objectives": [] }));
                o.insert("ticking_areas".into(), serde_json::json!([]));
                o.insert("spawn".into(), serde_json::Value::Null);
                // エンドの戦いの記録（倒した・ゲートウェイ・水晶・途中の体力）も捨てる。BDS のリセットは db ごと消すので DragonFight も消え、
                // 新しい種のエンドで初めからやり直し（卵も出る）。残すと「倒した」ままで、リセット後にドラゴンが出なかった。
                o.remove("end_fight");
            }
            karo_server::world::leveldb::write_synced(&world.join("karo-state.json"), serde_json::to_string_pretty(&j)?.as_bytes())?;
            kept.push("karo-state.json（ゲームルール・時刻）");
        }
    }
    println!("作り直した: {}（種 {before} → {seed}）", world.display());
    println!("残した物: level.dat・{}", kept.join("・"));
    println!("前のワールド: {}", prev.display());
    Ok(())
}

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
    // 写したワールドが保存の入れ替えの途中だったら終わらせる
    if let Some(m) = kwf::recover(world)? {
        eprintln!("書き出し: {m}");
    }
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
/// ネザーの要塞のブロック（ネザーレンガ・柵・階段）をチャンクごとに数える（12/16 KDS に移る前のワールドの要塞の範囲を作るため）。
/// out: 「cx cz レンガ 柵 階段 最小y 最大y」の行。out.chunks: ネザーにあるチャンクの全部（「cx cz」）
fn fortress_scan(db: &Path, out: &Path) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc, Value};
    use std::io::Write;
    let mut per: std::collections::BTreeMap<(i32, i32), [i32; 5]> = Default::default();
    let mut chunks: std::collections::BTreeSet<(i32, i32)> = Default::default();
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        let Some(k) = bedrock::parse_chunk_key(&r.key) else { continue };
        if k.pos.dim != 1 {
            continue;
        }
        chunks.insert((k.pos.x, k.pos.z));
        if k.tag != bedrock::TAG_SUBCHUNK {
            continue;
        }
        let Some(sc) = bedrock::decode_subchunk(&r.value) else { continue };
        let sy = sc.y.map(|y| y as i32).or(k.sub.map(|y| y as i32)).unwrap_or(0);
        let Some(l) = sc.layers.first() else { continue };
        let kinds: Vec<Option<usize>> = l
            .palette
            .iter()
            .map(|pb| {
                let mut rd = Reader::new(pb);
                let name = match nbt::read_root(&mut rd, Enc::LittleEndian) {
                    Ok((_, Value::Compound(c))) => match c.get("name") {
                        Some(Value::String(n)) => n.clone(),
                        _ => String::new(),
                    },
                    _ => String::new(),
                };
                match name.as_str() {
                    "minecraft:nether_brick" => Some(0),
                    "minecraft:nether_brick_fence" => Some(1),
                    "minecraft:nether_brick_stairs" => Some(2),
                    _ => None,
                }
            })
            .collect();
        if kinds.iter().all(|x| x.is_none()) {
            continue;
        }
        let bits = l.bits() as usize;
        if bits == 0 {
            // 1 種類だけのサブチャンク（全部その種類）
            if let Some(Some(kd)) = kinds.first() {
                let e = per.entry((k.pos.x, k.pos.z)).or_insert([0, 0, 0, i32::MAX, i32::MIN]);
                e[*kd] += 4096;
                e[3] = e[3].min(sy * 16);
                e[4] = e[4].max(sy * 16 + 15);
            }
            continue;
        }
        let per_word = 32 / bits;
        let mask = (1u32 << bits) - 1;
        for i in 0..4096usize {
            let w = l.words.get(i / per_word).copied().unwrap_or(0);
            let v = ((w >> ((i % per_word) * bits)) & mask) as usize;
            if let Some(Some(kd)) = kinds.get(v) {
                let y = sy * 16 + (i & 15) as i32;
                let e = per.entry((k.pos.x, k.pos.z)).or_insert([0, 0, 0, i32::MAX, i32::MIN]);
                e[*kd] += 1;
                e[3] = e[3].min(y);
                e[4] = e[4].max(y);
            }
        }
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    for ((x, z), e) in &per {
        writeln!(f, "{x} {z} {} {} {} {} {}", e[0], e[1], e[2], e[3], e[4])?;
    }
    let mut g = std::io::BufWriter::new(std::fs::File::create(out.with_extension("chunks"))?);
    for (x, z) in &chunks {
        writeln!(g, "{x} {z}")?;
    }
    eprintln!("ネザーのチャンク {}・要塞のブロックのあるチャンク {}", chunks.len(), per.len());
    Ok(())
}

/// subset: 一部のチャンクとチャンク以外の記録だけを新しい LevelDB へ（12/18 ネザー要塞の湧きを BDS と KDS で比べるため）
fn subset(db: &Path, out: &Path, dim: i32, c0: (i32, i32), c1: (i32, i32)) -> R<()> {
    let mut w = DbWriter::create(out)?;
    let (mut nc, mut ng) = (0u64, 0u64);
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        match bedrock::parse_chunk_key(&r.key) {
            Some(k) => {
                if k.pos.dim != dim || k.pos.x < c0.0 || k.pos.x > c1.0 || k.pos.z < c0.1 || k.pos.z > c1.1 {
                    continue;
                }
                nc += 1;
            }
            None => ng += 1,
        }
        w.add(&r.key, &r.value)?;
    }
    w.finish()?;
    eprintln!("subset: チャンクの記録 {nc}・ほか {ng}");
    Ok(())
}

/// チャンクの形（x z [次元] tag [サブ]）をしたキーなら (x, z, 次元, tag)。parse_chunk_key が知らない tag も拾う
fn chunk_shaped(k: &[u8]) -> Option<(i32, i32, i32, u8)> {
    let i32_at = |o: usize| i32::from_le_bytes(k[o..o + 4].try_into().unwrap());
    match k.len() {
        9 | 10 => Some((i32_at(0), i32_at(4), 0, k[8])),
        13 | 14 => {
            let d = i32_at(8);
            (d == 1 || d == 2).then(|| (i32_at(0), i32_at(4), d, k[12]))
        }
        _ => None,
    }
}

/// rawtag（12/19）: チャンクの形のキーで、その次元・tag の記録の中身を 16 進で全部出す（KDS の知らない tag 0x41 などを見る）。
/// チャンクを「cx,cz」で並べればそれだけ、無ければ頭から max 件。出力「cx cz 長さ 16進」
fn rawtag(db: &Path, dim: i32, tag: u8, want: &[(i32, i32)], max: usize) -> R<()> {
    let mut n = 0;
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        let Some((x, z, d, t)) = chunk_shaped(&r.key) else { continue };
        if d != dim || t != tag || (!want.is_empty() && !want.contains(&(x, z))) {
            continue;
        }
        let h: String = r.value.iter().map(|b| format!("{b:02x}")).collect();
        println!("{x} {z} {} {h}", r.value.len());
        n += 1;
        if n >= max {
            break;
        }
    }
    Ok(())
}

/// subset-multi（12/19）: 要塞ごとの小さな LevelDB を 1 回の読みで作る
fn subset_multi(db: &Path, dim: i32, plan: &Path, out: &Path) -> R<()> {
    // 名前 → 範囲（チャンク）
    let mut names: Vec<String> = vec![];
    let mut rects: Vec<(usize, i32, i32, i32, i32)> = vec![];
    for l in std::fs::read_to_string(plan)?.lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        if v.len() < 5 || v[0].starts_with('#') {
            continue;
        }
        let n = |i: usize| v[i].parse::<i32>().map_err(|e| format!("計画の数が読めない {l}: {e}"));
        let idx = match names.iter().position(|x| x == v[0]) {
            Some(i) => i,
            None => {
                names.push(v[0].to_string());
                names.len() - 1
            }
        };
        rects.push((idx, n(1)?.min(n(3)?), n(2)?.min(n(4)?), n(1)?.max(n(3)?), n(2)?.max(n(4)?)));
    }
    let mut ws: Vec<DbWriter> = names.iter().map(|n| DbWriter::create(&out.join(n).join("db"))).collect::<Result<_, _>>()?;
    // BDS が開くのに要る小さな記録だけ（チャンクの記録が指す LevelChunkMetaDataDictionary・バイオームの番号など）
    const KEEP: &[&[u8]] = &[b"LevelChunkMetaDataDictionary", b"BiomeData", b"BiomeIdsTable", b"DimensionNameIdTable", b"Nether", b"Overworld", b"TheEnd", b"AutonomousEntities"];
    let mut counts = vec![0u64; names.len()];
    let mut hit: Vec<usize> = vec![];
    let mut odd: std::collections::BTreeMap<u8, u64> = Default::default();
    for r in DbIter::open(db, filter_for(db))? {
        let r = r?;
        hit.clear();
        match bedrock::parse_chunk_key(&r.key) {
            Some(k) => {
                if k.pos.dim != dim {
                    continue;
                }
                for &(i, x0, z0, x1, z1) in &rects {
                    if k.pos.x >= x0 && k.pos.x <= x1 && k.pos.z >= z0 && k.pos.z <= z1 && !hit.contains(&i) {
                        hit.push(i);
                    }
                }
            }
            None => {
                if KEEP.contains(&r.key.as_slice()) {
                    hit.extend(0..names.len());
                } else if let Some((x, z, d, tag)) = chunk_shaped(&r.key) {
                    // チャンクの形をしたキーで、KDS の知らない tag（12/19: これを捨てた写しでは、BDS が要塞の多くのチャンクで
                    // 要塞のモブを湧かせなかった。全部写した写しでは湧いた）。範囲に入れば写す
                    if d == dim {
                        *odd.entry(tag).or_default() += 1;
                        for &(i, x0, z0, x1, z1) in &rects {
                            if x >= x0 && x <= x1 && z >= z0 && z <= z1 && !hit.contains(&i) {
                                hit.push(i);
                            }
                        }
                    }
                }
            }
        }
        for &i in &hit {
            ws[i].add(&r.key, &r.value)?;
            counts[i] += 1;
        }
    }
    for (t, n) in &odd {
        eprintln!("subset-multi: KDS の知らない tag 0x{t:02x} の記録 {n}（この次元の全部。範囲の分だけ写した）");
    }
    for (w, (n, c)) in ws.into_iter().zip(names.iter().zip(&counts)) {
        w.finish()?;
        eprintln!("subset-multi: {n} 記録 {c}");
    }
    Ok(())
}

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
    // KARO_DIM=1 でネザー（12/19）
    let w = match std::env::var("KARO_DIM").ok().and_then(|v| v.parse::<i32>().ok()) {
        Some(d) if d != 0 => w.in_dim(d),
        _ => w,
    };
    match w.block_at([x, y, z], &blocks, air, stone) {
        Some(h) => {
            println!("{x} {y} {z}: {}", w.describe(h));
            if let Some(b) = blocks.by_hash(h) {
                let st: Vec<String> = b.states.0.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
                println!("  状態: {}", st.join(", "));
            }
        }
        None => println!("{x} {y} {z}: チャンクが無い"),
    }
    if let Some((_, l1)) = w.layers_at([x, y, z], &blocks, air, stone) {
        if let Some(b) = blocks.by_hash(l1) {
            let st: Vec<String> = b.states.0.iter().map(|(k, v)| format!("{k}={v:?}")).collect();
            println!("  2 層目: {} [{}]", b.name, st.join(", "));
        }
    }
    Ok(())
}

/// 箱の中の空気でないブロックを 1 行ずつ: boxdump <ワールド> x0 y0 z0 x1 y1 z1（「x y z 名前 [状態] | 2 層目」）。
/// 本番の装置の形を写して試験ワールドを作るため（#1566）
fn boxdump(world: &Path, a: [i32; 3], b: [i32; 3]) -> R<()> {
    let blocks = karo_server::data::Blocks::load();
    let air = blocks.default_of("minecraft:air").unwrap().network_hash;
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    let st = |h: u32| match blocks.by_hash(h) {
        Some(b) => {
            let st: Vec<String> = b.states.0.iter().map(|(k, v)| format!("{k}={}", karo_server::world::bds_export::nbt_text(v))).collect();
            format!("{} [{}]", b.name.trim_start_matches("minecraft:"), st.join(","))
        }
        None => format!("?{h}"),
    };
    for x in a[0].min(b[0])..=a[0].max(b[0]) {
        for z in a[2].min(b[2])..=a[2].max(b[2]) {
            for y in a[1].min(b[1])..=a[1].max(b[1]) {
                let Some((l0, l1)) = w.layers_at([x, y, z], &blocks, air, stone) else { continue };
                if l0 == air && l1 == air {
                    continue;
                }
                let two = if l1 != air { format!(" | {}", st(l1)) } else { String::new() };
                println!("{x} {y} {z} {}{two}", st(l0));
            }
        }
    }
    Ok(())
}

/// チャンクの地図: chunkmap <ワールド> <次元> <cx0> <cz0> <cx1> <cz1>。1 文字ずつ（行が z・列が x）
/// 「 」記録なし・「u」地形の記録なし（ungenerated）・「0」サブチャンクはあるが全部空気・「#」空気でないブロックあり
/// KARO_CHUNKMAP_TAGS=1 で、チャンクごとの記録（タグ・サブチャンクの y・空気でない数）も出す
fn chunkmap(world: &Path, dim: i32, c0: (i32, i32), c1: (i32, i32)) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let tags = std::env::var_os("KARO_CHUNKMAP_TAGS").is_some();
    let mut regions: HashMap<(i32, i32), Option<Region>> = HashMap::new();
    let mut lines = vec![];
    let mut counts: std::collections::BTreeMap<char, usize> = Default::default();
    for cz in c0.1..=c1.1 {
        let mut line = format!("{cz:>6} ");
        for cx in c0.0..=c1.0 {
            let pos = ChunkPos { x: cx, z: cz, dim };
            let r = regions.entry((cx >> 5, cz >> 5)).or_insert_with(|| Region::open(&kwf::region_path(world, dim, cx >> 5, cz >> 5)).ok());
            let ch = match r {
                None => ' ',
                Some(r) => {
                    let air: Vec<bool> = r.states.list.iter().map(|b| nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok().and_then(|c| c.str("name").map(|n| n.ends_with(":air"))).unwrap_or(false)).collect();
                    match r.read(pos)? {
                        None => ' ',
                        Some(c) if karo_server::world::source::ungenerated(&c) => {
                            if tags {
                                println!("{cx} {cz} u {:?}", c.entries.iter().map(|e| format!("{:#x}", e.tag)).collect::<Vec<_>>());
                            }
                            'u'
                        }
                        Some(c) => {
                            let mut solid = 0usize;
                            let mut subs = vec![];
                            for e in &c.entries {
                                if let kwf::Payload::Sub { layers, y, .. } = &e.payload {
                                    subs.push(y.unwrap_or(e.sub.unwrap_or(0)));
                                    if let Some((h, words, pal)) = layers.first() {
                                        let bits = *h >> 1;
                                        for i in 0..4096 {
                                            let pi = if bits == 0 { 0 } else { let per = 32 / bits as usize; ((words[i / per] >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize };
                                            if !pal.get(pi).is_some_and(|&s| air.get(s as usize).copied().unwrap_or(false)) {
                                                solid += 1;
                                            }
                                        }
                                    }
                                }
                            }
                            if tags {
                                println!("{cx} {cz} 空気でない {solid} サブチャンク {subs:?} 記録 {:?}", c.entries.iter().filter(|e| e.sub.is_none()).map(|e| format!("{:#x}", e.tag)).collect::<Vec<_>>());
                            }
                            if solid > 0 { '#' } else { '0' }
                        }
                    }
                }
            };
            *counts.entry(ch).or_default() += 1;
            line.push(ch);
        }
        lines.push(line);
    }
    println!("       x {}〜{}", c0.0, c1.0);
    for l in lines {
        println!("{l}");
    }
    println!("数 {counts:?}");
    Ok(())
}

/// 地上のチャンクの真ん中（y）のバイオーム（Data3D）を数え、バイオームごとに最初の 3 チャンクを出す（自然湧きの試験の場所探し）
/// biome-at <ワールド> <次元> x y z [x y z ...]: その場所のバイオームの番号（チャンクの Data3D。12/19 要塞の湧きとバイオームを見るため）
fn biome_at(world: &Path, dim: i32, pts: &[i32]) -> R<()> {
    let blocks = karo_server::data::Blocks::load();
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    let w = if dim != 0 { w.in_dim(dim) } else { w };
    for p in pts.chunks(3) {
        let [x, y, z] = [p[0], p[1], p[2]];
        let b = w.raw_record(x >> 4, z >> 4, bedrock::TAG_DATA3D, &blocks, stone).and_then(|raw| karo_server::game::mobs::spawn::biome_in_data3d(&raw, [x, y, z]));
        println!("{x} {y} {z} {}", b.map(|v| v.to_string()).unwrap_or("-".into()));
    }
    Ok(())
}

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

/// 地上の「地形の無いチャンク」（source::ungenerated。地形生成があれば読むときに作り直される）を数えて位置・記録の種類・箱などを出す（12/13 資源4 (-25,110) がまるごと空気）
fn hollow(world: &Path) -> R<()> {
    let mut n = 0;
    let mut all = 0;
    for &(d, rx, rz) in &kwf::list_regions(world)? {
        if d != 0 {
            continue;
        }
        let mut r = Region::open(&kwf::region_path(world, d, rx, rz))?;
        for (lx, lz) in r.present() {
            let (cx, cz) = (rx * 32 + lx, rz * 32 + lz);
            let pos = bedrock::ChunkPos { x: cx, z: cz, dim: 0 };
            let Some(c) = r.read(pos)? else { continue };
            all += 1;
            if karo_server::world::source::ungenerated(&c) {
                n += 1;
                let tags: Vec<String> = c.entries.iter().map(|e| format!("{:#x}", e.tag)).collect();
                // ブロックエンティティの id と位置（何が書いたかの手がかり）
                let mut ids = vec![];
                for e in &c.entries {
                    if let (bedrock::TAG_BLOCK_ENTITY, kwf::Payload::Raw(v)) = (e.tag, &e.payload) {
                        let mut rd = karo_server::proto::io::Reader::new(v);
                        while let Ok(b) = karo_server::proto::nbt::read_compound(&mut rd, karo_server::proto::nbt::Enc::LittleEndian) {
                            ids.push(format!("{}@{},{},{}", b.str("id").unwrap_or("?"), b.int("x").unwrap_or(0), b.int("y").unwrap_or(0), b.int("z").unwrap_or(0)));
                            if ids.len() >= 4 {
                                break;
                            }
                        }
                    }
                }
                println!("{cx} {cz}  x {}〜{} z {}〜{}  記録 {}  {}", cx * 16, cx * 16 + 15, cz * 16, cz * 16 + 15, tags.join(","), ids.join(" "));
            }
        }
    }
    println!("中身の無いチャンク {n} / {all}");
    Ok(())
}

/// 持ち主のピストンが無い頭（piston_arm_collision）と、動きかけのまま残った moving_block を数える（#1610）。
/// 状態表に頭か moving_block があるリージョンだけ見る
fn arms(world: &Path) -> R<()> {
    use karo_server::game::redstone::kind;
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let blocks = karo_server::data::Blocks::load();
    let air = blocks.default_of("minecraft:air").unwrap().network_hash;
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let name = |h: u32| blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:").to_string()).unwrap_or_default();
    let watch: std::collections::HashMap<u32, i32> = blocks
        .states
        .iter()
        .filter(|b| b.name.ends_with("piston_arm_collision") || b.name == "minecraft:moving_block")
        .map(|b| (b.network_hash, b.states.int("facing_direction").map(|v| v as i32).unwrap_or(-1)))
        .collect();
    let w = karo_server::world::source::KwfWorld::open(world, &blocks)?;
    let (mut heads, mut lone, mut moving) = (0, 0, 0);
    for &(d, rx, rz) in &kwf::list_regions(world)? {
        if d != 0 {
            continue;
        }
        let r = Region::open(&kwf::region_path(world, d, rx, rz))?;
        let has = r.states.list.iter().any(|b| {
            nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok().is_some_and(|c| c.str("name").is_some_and(|n| n.ends_with("piston_arm_collision") || n == "minecraft:moving_block"))
        });
        if !has {
            continue;
        }
        for (lx, lz) in r.present() {
            let (cx, cz) = (rx * 32 + lx, rz * 32 + lz);
            for y in -64..320 {
                for x in 0..16 {
                    for z in 0..16 {
                        let p = [cx * 16 + x, y, cz * 16 + z];
                        let Some(h) = w.block_at(p, &blocks, air, stone) else { continue };
                        let Some(&f) = watch.get(&h) else { continue };
                        if name(h) == "moving_block" {
                            moving += 1;
                            println!("動きかけ {p:?}");
                            continue;
                        }
                        heads += 1;
                        let q = kind::side(p, kind::opp(kind::piston_face(f)));
                        let own = w.block_at(q, &blocks, air, stone).unwrap_or(air);
                        let ok = name(own).ends_with("piston") && blocks.by_hash(own).and_then(|b| b.states.int("facing_direction")).map(|v| v as i32) == Some(f);
                        if !ok {
                            lone += 1;
                            println!("持ち主なし {p:?} 根元 {}", name(own));
                        }
                    }
                }
            }
        }
    }
    println!("頭 {heads} 持ち主なし {lone} 動きかけ {moving}");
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

/// ワールドが壊れていないか（落ちた・ディスクが一杯のあと）: リージョンの全チャンクの CRC と展開、globals.kwg の CRC と全件、
/// karo-state.json・dims.json・script/dynamic_properties.json が JSON として読めるか、players/・maps/ の NBT が読めるか、書きかけの一時ファイル。
/// 壊れたものを並べて、1 つでもあれば終了コード 1
fn check(world: &Path) -> R<()> {
    use karo_server::proto::io::Reader;
    use karo_server::proto::nbt::{self, Enc};
    let t0 = Instant::now();
    let mut bad: Vec<String> = vec![];
    if world.join(kwf::JOURNAL).exists() {
        println!("  注意: {} がある（保存の入れ替えの途中で落ちた。karo-server か export が開くと終わらせる）", kwf::JOURNAL);
    }
    let (mut nreg, mut nchunk) = (0u64, 0u64);
    for (d, x, z) in kwf::list_regions(world)? {
        nreg += 1;
        let path = kwf::region_path(world, d, x, z);
        let mut r = match Region::open(&path) {
            Ok(r) => r,
            Err(e) => {
                bad.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        for (lx, lz) in r.present() {
            let p = ChunkPos { x: x * 32 + lx, z: z * 32 + lz, dim: d };
            match r.read(p) {
                Ok(Some(c)) => {
                    nchunk += 1;
                    for e in &c.entries {
                        if let Err(er) = kwf::entry_value(e, &r.states) {
                            bad.push(format!("チャンク {p:?} tag {:#x}: {er}", e.tag));
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => bad.push(format!("チャンク {p:?}: {e}")),
            }
        }
    }
    let mut nglob = 0u64;
    match kwf::GlobalsReader::open(world) {
        Ok(mut g) => loop {
            match g.next_entry() {
                Ok(Some(_)) => nglob += 1,
                Ok(None) => {
                    if nglob != g.count {
                        bad.push(format!("globals.kwg: 件数が {nglob}（頭には {}）", g.count));
                    }
                    break;
                }
                Err(e) => {
                    bad.push(format!("globals.kwg: {e}"));
                    break;
                }
            }
        },
        Err(e) => bad.push(format!("globals.kwg: {e}")),
    }
    for f in ["karo-state.json", "dims.json", "script/dynamic_properties.json", "kwf.json"] {
        let p = world.join(f);
        if let Ok(t) = std::fs::read_to_string(&p) {
            if serde_json::from_str::<serde_json::Value>(&t).is_err() {
                bad.push(format!("{f}: JSON として読めない（{} バイト）", t.len()));
            }
        }
    }
    let mut nfiles = 0u64;
    for sub in ["players", "maps"] {
        let Ok(rd) = std::fs::read_dir(world.join(sub)) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "dat") {
                nfiles += 1;
                let b = std::fs::read(&p)?;
                if nbt::read_compound(&mut Reader::new(&b), Enc::LittleEndian).is_err() && nbt::read_root(&mut Reader::new(&b), Enc::LittleEndian).is_err() {
                    bad.push(format!("{}: NBT として読めない（{} バイト）", p.display(), b.len()));
                }
            }
        }
    }
    // 書きかけの一時ファイル（落ちたときに残る。中身は使われない）
    let mut tmps = vec![];
    let mut stack = vec![world.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let n = e.file_name().to_string_lossy().to_string();
            if p.is_dir() {
                stack.push(p);
            } else if n.ends_with(".tmp") || n.ends_with(".tmp-write") || n.ends_with(".pending") {
                tmps.push(p.display().to_string());
            }
        }
    }
    println!("リージョン {nreg}・チャンク {nchunk}・globals {nglob}・プレイヤー/地図 {nfiles}・一時ファイル {}・{:.1}s", tmps.len(), t0.elapsed().as_secs_f32());
    for t in &tmps {
        println!("  一時ファイル: {t}");
    }
    if bad.is_empty() {
        println!("OK: 壊れていない");
        Ok(())
    } else {
        for b in &bad {
            println!("  壊れている: {b}");
        }
        println!("NG: {} 件", bad.len());
        std::process::exit(1)
    }
}

/// 保存の重さを測る（写しのワールドで。中身を変える）: 地上のチャンクを <数> 個「変えた」にして（0x32 の記録に印を足す）、
/// 保存（KwfWorld::save）にかかる時間と、保存の間に別のスレッドがワールドの錠を待った最長（本体の tick が止まる長さの目安）を出す。
/// <回> 回くり返す（2 回目からは同じチャンクを変えたまま）
fn savebench(world: &Path, n: usize, rounds: usize) -> R<()> {
    let blocks = karo_server::data::Blocks::load();
    let air = blocks.default_of("minecraft:air").unwrap().network_hash;
    let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
    let w = std::sync::Arc::new(karo_server::world::source::KwfWorld::open(world, &blocks)?);
    let mut list = vec![];
    for &(d, rx, rz) in &kwf::list_regions(world)? {
        if d != 0 {
            continue;
        }
        let r = Region::open(&kwf::region_path(world, d, rx, rz))?;
        for (lx, lz) in r.present() {
            list.push((rx * 32 + lx, rz * 32 + lz));
        }
    }
    // 散らす（人が散っているときと同じく、多くのリージョンにまたがる）
    let step = (list.len() / n.max(1)).max(1);
    let pick: Vec<(i32, i32)> = list.iter().step_by(step).take(n).copied().collect();
    let regions: std::collections::HashSet<(i32, i32)> = pick.iter().map(|&(x, z)| (x >> 5, z >> 5)).collect();
    println!("チャンク {} 個（{} リージョン）を変える", pick.len(), regions.len());
    for round in 0..rounds {
        let t = Instant::now();
        for &(x, z) in &pick {
            w.set_raw_record(x, z, 0x7f, Some(format!("bench{round}").into_bytes()), &blocks, stone);
        }
        let t_edit = t.elapsed();
        // 錠を待つ長さ（1 ms ごとに 1 ブロック読む）
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let probe = {
            let (w, stop, blocks) = (w.clone(), stop.clone(), karo_server::data::Blocks::load());
            std::thread::spawn(move || {
                let mut worst = std::time::Duration::ZERO;
                let mut k = 0;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let t = Instant::now();
                    let _ = w.block_at([k % 64, 64, 0], &blocks, air, stone);
                    worst = worst.max(t.elapsed());
                    k += 1;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                worst
            })
        };
        let t = Instant::now();
        let saved = w.save()?;
        let t_save = t.elapsed();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let worst = probe.join().unwrap();
        println!("{round}: 変える {t_edit:?}・保存 {saved} 個 {t_save:?}・錠を待った最長 {worst:?}");
    }
    Ok(())
}

/// dp-orphans <ワールド> [--list <書く先>] [--apply]: 動的プロパティの持ち主のうち、ワールドのどこにも残っていないモブの分を数える。
/// 何も付けなければ数えるだけ。--list で番号と件数の一覧を書く。--apply のときだけ、控えを取って消す（本体を止めてから。script/dp_clean.rs）
fn dp_orphans(world: &Path, opt: &[String]) -> R<()> {
    use karo_server::script::dp_clean as dc;
    let run = opt.iter().any(|o| o == "--apply");
    let list = opt.iter().position(|o| o == "--list").and_then(|i| opt.get(i + 1));
    let r = if run {
        let (r, bak) = dc::apply(world)?;
        println!("消した。控え: {}", bak.display());
        r
    } else {
        dc::report(world)?
    };
    for (k, c) in &r.kinds {
        println!("{k}: 持ち主 {}・{} 件{}", c.owners, c.keys, if *k == dc::ORPHAN { if run { " ← 消した" } else { " ← --apply で消す" } } else { "" });
    }
    if let Some(f) = list {
        std::fs::write(f, r.orphans.iter().map(|(id, n)| format!("{id}\t{n}\n")).collect::<String>())?;
        println!("一覧: {f}");
    }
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
        Some("dp-orphans") => dp_orphans(&p(2), &a[3.min(a.len())..]),
        Some("check") => check(&p(2)),
        Some("savebench") => savebench(&p(2), a.get(3).and_then(|v| v.parse().ok()).unwrap_or(1000), a.get(4).and_then(|v| v.parse().ok()).unwrap_or(3)),
        Some("strongholds") => strongholds(&p(2)),
        Some("hollow") => hollow(&p(2)),
        Some("arms") => arms(&p(2)),
        Some("chunkmap") => {
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            chunkmap(&p(2), n(3), (n(4), n(5)), (n(6), n(7)))
        }
        Some("biomes") => biomes(&p(2), a.get(3).and_then(|v| v.parse().ok()).unwrap_or(64)),
        Some("hash") => hash(&p(2)),
        Some("keys") => keys(&p(2)),
        Some("diff") => {
            let ok = karo_server::world::bds_export::diff(&p(2), &p(3), a.get(4).and_then(|v| v.parse().ok()).unwrap_or(5))?;
            println!("{}", if ok { "OK: ブロック・ブロックエンティティ・プレイヤー・地図が残っている" } else { "NG: 違いがある" });
            Ok(())
        }
        Some("reset") => reset(&p(2), a.get(3).map(String::as_str)),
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
        Some("fortress-scan") => fortress_scan(&p(2), &p(3)),
        Some("biome-at") => {
            let v: Vec<i32> = a[4..].iter().filter_map(|x| x.parse().ok()).collect();
            biome_at(&p(2), a.get(3).and_then(|x| x.parse().ok()).unwrap_or(0), &v)
        }
        Some("rawtag") => {
            let want: Vec<(i32, i32)> = a.iter().skip(5).filter_map(|v| v.split_once(',')).filter_map(|(x, z)| Some((x.parse().ok()?, z.parse().ok()?))).collect();
            let max = a.iter().skip(5).find(|v| !v.contains(',')).and_then(|v| v.parse().ok()).unwrap_or(if want.is_empty() { 5 } else { usize::MAX });
            rawtag(&p(2), a[3].parse().unwrap_or(1), u8::from_str_radix(a[4].trim_start_matches("0x"), 16).unwrap_or(0x41), &want, max)
        }
        Some("subset-multi") => subset_multi(&p(2), a.get(3).and_then(|x| x.parse().ok()).unwrap_or(1), &p(4), &p(5)),
        Some("subset") => {
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            subset(&p(2), &p(3), n(4), (n(5), n(6)), (n(7), n(8)))
        }
        Some("block") => {
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            block(&p(2), n(3), n(4), n(5))
        }
        Some("bes") => {
            // チャンクのブロックエンティティを全部（KWF）: bes <world> <cx> <cz>
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            let blocks = karo_server::data::Blocks::load();
            let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
            let w = karo_server::world::source::KwfWorld::open(&p(2), &blocks)?;
            for c in w.block_entities_in(n(3), n(4), &blocks, stone) {
                println!("{}", karo_server::world::bds_export::nbt_text(&karo_server::proto::nbt::Value::Compound(c)));
            }
            Ok(())
        }
        Some("boxdump") => {
            let n = |i: usize| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(0);
            boxdump(&p(2), [n(3), n(4), n(5)], [n(6), n(7), n(8)])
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
