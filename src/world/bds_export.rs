//! KWF → BDS（LevelDB）へ戻すときの、karo-server が KWF の外や独自の形で持っているものの書き直し。
//! karo-world export が使う。チャンクと globals.kwg はそのまま戻し、ここで作った記録で上書き・追加する。
//!
//! - チャンクの 0x32（古い形のエンティティ。karo-server のモブの置き場）→ actorprefix<StorageKey> と digp<チャンク>
//!   （BDS 1.26.66 が書くのと同じ形。0x32 は書かない）。definitions が自分の名前だけのモブは、湧いたときの component_groups を足す
//! - <ワールド>/handoff-entities.nbt（落ちている物・経験値。止めるときに書く）→ actorprefix の minecraft:item / minecraft:xp_orb
//! - <ワールド>/players/<xuid|name-名前>.dat → player_server_<uuid>（元の記録があれば karo が持つ欄だけ上書き。エンダーチェストなどは残る）
//!   と、つなぎの player_<MsaId|SelfSignedId>
//! - <ワールド>/maps/map_<id>.dat → map_<id>
//! - <ワールド>/karo-state.json → level.dat（時刻・天気・ゲームルール・難しさ・出現地点）・WorldClocks・scoreboard・mobevents・
//!   tickingarea_<uuid>・TheEnd（DragonFight）
//!
//! 形は BDS 1.26.66 が書いた LevelDB を読んで合わせた（PLAN.md の「BDS へ戻す」）。
//! 新しいエンティティ（actorprefix・digp）はチャンクを読みながら見つかるので、最後に LevelDB のレベル 0 のファイルとして重ねる。

use super::bedrock::ChunkPos;
use super::kwf;
use crate::proto::io::Reader;
use crate::proto::nbt::{self, Compound, Enc, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

type R<T> = Result<T, Box<dyn std::error::Error>>;

pub const TAG_LEGACY_ENTITY: u8 = 0x32;

/// NBT を 1 行の文字列に（調べる用）。
pub fn nbt_text(v: &Value) -> String {
    let mut s = String::new();
    write_text(&mut s, v);
    s
}

fn write_text(s: &mut String, v: &Value) {
    use std::fmt::Write;
    match v {
        Value::Byte(x) => write!(s, "{x}b").unwrap(),
        Value::Short(x) => write!(s, "{x}s").unwrap(),
        Value::Int(x) => write!(s, "{x}").unwrap(),
        Value::Long(x) => write!(s, "{x}L").unwrap(),
        Value::Float(x) => write!(s, "{x}f").unwrap(),
        Value::Double(x) => write!(s, "{x}d").unwrap(),
        Value::ByteArray(b) => write!(s, "[B;{} bytes]", b.len()).unwrap(),
        Value::String(t) => write!(s, "{t:?}").unwrap(),
        Value::List(t, l) => {
            write!(s, "[{t}:").unwrap();
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write_text(s, x);
            }
            s.push(']');
        }
        Value::Compound(c) => {
            s.push('{');
            for (i, (k, x)) in c.0.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write!(s, "{k}:").unwrap();
                write_text(s, x);
            }
            s.push('}');
        }
        Value::IntArray(a) => write!(s, "[I;{a:?}]").unwrap(),
        Value::LongArray(a) => write!(s, "[L;{a:?}]").unwrap(),
    }
}

/// globals のキーの種類（先頭の英字と _ まで。数字・バイナリの前で切る）。
pub fn key_family(k: &[u8]) -> String {
    let n = k.iter().take_while(|&&b| b.is_ascii_alphabetic() || b == b'_' || b == b'~').count();
    if n == 0 {
        return format!("<{:02x}…>", k.first().copied().unwrap_or(0));
    }
    String::from_utf8_lossy(&k[..n]).into_owned()
}

// ---- 小物 ----

/// MD5 の名前ベースの UUID（版 3）。
pub fn uuid_v3(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    let mut h: [u8; 16] = Md5::digest(data).into();
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    let x: Vec<String> = h.iter().map(|b| format!("{b:02x}")).collect();
    let s = x.concat();
    format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

/// Xbox のログインの identity（BDS の MsaId）。XUID から決まる（gophertunnel の identityFromXUID と同じ）。
pub fn identity_from_xuid(xuid: &str) -> String {
    uuid_v3(format!("pocket-auth-1-xuid:{xuid}").as_bytes())
}

/// BDS の DimensionNameIdTable（{entries: {名前: int}}）→ 名前と番号（karo-world import が dims.json に書く）
pub fn dims_from_bds(b: &[u8]) -> Vec<(String, i32)> {
    let Some(c) = read_nbt(b) else { return vec![] };
    let Some(Value::Compound(e)) = c.get("entries") else { return vec![] };
    e.0.iter().filter_map(|(k, v)| if let Value::Int(d) = v { Some((k.clone(), *d)) } else { None }).collect()
}

fn read_nbt(b: &[u8]) -> Option<Compound> {
    nbt::read_compound(&mut Reader::new(b), Enc::LittleEndian).ok()
}

fn to_bytes(c: &Compound) -> Vec<u8> {
    nbt::to_bytes(Enc::LittleEndian, c)
}

fn f3(v: [f32; 3]) -> Value {
    Value::List(5, v.iter().map(|&x| Value::Float(x)).collect())
}

fn floats(c: &Compound, k: &str) -> Option<Vec<f32>> {
    match c.get(k) {
        Some(Value::List(_, l)) => Some(l.iter().filter_map(|v| if let Value::Float(f) = v { Some(*f) } else { None }).collect()),
        _ => None,
    }
}

/// 湧いたときの component_groups（tools/spawn-groups-from-bp.py が作る）
struct SpawnGroups {
    adult: Vec<String>,
    baby: Vec<String>,
    all: HashSet<String>,
}

fn spawn_groups() -> &'static HashMap<String, SpawnGroups> {
    static T: std::sync::OnceLock<HashMap<String, SpawnGroups>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let raw: Vec<u8> = crate::data::vanilla()
            .bp_dir
            .as_ref()
            .and_then(|bp| std::fs::read(bp.parent()?.join("spawn_groups.json")).ok())
            .unwrap_or_else(|| include_bytes!("../../data/vanilla/1.26.66/spawn_groups.json").to_vec());
        let j: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
        let list = |v: &serde_json::Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
        j.as_object()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), SpawnGroups { adult: list(&v["adult"]), baby: list(&v["baby"]), all: list(&v["groups"]).into_iter().collect() })).collect())
            .unwrap_or_default()
    })
}

/// karo の保存した definitions（自分の名前だけ）を、BDS が書く形（+名前・+湧いたときのグループ）にする。
/// 飼い慣らした（_wild → _tame/_tamed）・毛を刈った（wooly → sheared）も合わせる。
fn fill_definitions(c: &mut Compound) {
    let id = c.str("identifier").unwrap_or("").to_string();
    let n = match c.get("definitions") {
        Some(Value::List(_, l)) => l.len(),
        _ => 0,
    };
    if n > 1 {
        return;
    }
    let Some(sg) = spawn_groups().get(&id) else { return };
    let baby = c.int("IsBaby") == Some(1);
    let tamed = c.int("IsTamed") == Some(1);
    let sheared = c.int("Sheared") == Some(1);
    let mut groups: Vec<String> = if baby { sg.baby.clone() } else { sg.adult.clone() };
    for g in groups.iter_mut() {
        if tamed && g.ends_with("_wild") {
            let base = &g[..g.len() - 5];
            if let Some(t) = [format!("{base}_tame"), format!("{base}_tamed")].into_iter().find(|t| sg.all.contains(t)) {
                *g = t;
            }
        }
        if sheared && g.contains("wooly") {
            let t = g.replace("wooly", "sheared");
            if sg.all.contains(&t) {
                *g = t;
            }
        }
    }
    if sheared {
        if let Some(t) = sg.all.iter().find(|x| x.ends_with("sheep_sheared")) {
            if !groups.contains(t) {
                groups.push(t.clone());
            }
        }
    }
    let mut defs = vec![Value::String(format!("+{id}"))];
    defs.extend(groups.into_iter().map(|g| Value::String(format!("+{g}"))));
    c.insert("definitions", Value::List(8, defs));
}

/// 書き出しの数（最後に出す）
#[derive(Default, Debug)]
pub struct Counts {
    pub entities: usize,
    pub entity_chunks: usize,
    pub ground: usize,
    pub players_new: usize,
    pub players_merged: usize,
    pub players_skipped: usize,
    pub maps: usize,
    pub ticking_areas: usize,
    pub objectives: usize,
    pub lossy_players: usize,
    /// スクリプトの動的プロパティ（ワールド・プレイヤー）の数
    pub dynprops: usize,
    /// karo-server が取り込んで消した BDS の actorprefix（絵画・結び目）
    pub taken_removed: usize,
}

pub struct Exporter {
    root: PathBuf,
    /// globals への上書き（Some 置き換え・足す / None 消す）。キーの順
    pub replace: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    /// 書き直した level.dat（無ければ元のまま）
    pub level_dat: Option<Vec<u8>>,
    /// 新しいエンティティの StorageKey の上 4 バイト（BDS の worldStartCount の反転と同じ数え方）
    a: u32,
    b: u32,
    /// 元の digp（中身があるもの）
    old_digp: HashMap<Vec<u8>, Vec<u8>>,
    new_digp: BTreeMap<Vec<u8>, Vec<u8>>,
    actors: Vec<(Vec<u8>, Vec<u8>)>,
    /// 首ひもの結び目: karo の UniqueID → 書いた UniqueID（モブの LeasherID を付け替える）
    knot_uid: HashMap<i64, i64>,
    /// 飼い主の鍵（karo の XUID・名前からの数）→ BDS のプレイヤーの UniqueID（飼っている動物の OwnerNew を直す）
    owner_uid: HashMap<i64, i64>,
    /// LeasherID のあるモブ（actors の何番目・NBT）。overlay で付け替えて書き直す
    leashed: Vec<(usize, Compound)>,
    /// player_server_<…> → 書く NBT（元の記録を読んだら合わせる）
    players: HashMap<String, Compound>,
    pub counts: Counts,
    pub notes: Vec<String>,
}

/// LevelDB のキーの中で、BDS の文字列（NBT の String）にそのまま入るように、どのバイトも 0x80 未満の数にする。
fn next_ascii(mut v: u32) -> u32 {
    loop {
        if v.to_be_bytes().iter().all(|&b| b < 0x80) {
            return v;
        }
        v = v.wrapping_add(1);
    }
}

impl Exporter {
    /// globals.kwg と KWF の外のファイルを読み、上書きする記録を用意する。
    pub fn prepare(world: &Path, extra: Vec<(Vec<u8>, Vec<u8>)>) -> R<Self> {
        let mut ex = Exporter {
            root: world.to_path_buf(),
            replace: extra.into_iter().map(|(k, v)| (k, Some(v))).collect(),
            level_dat: None,
            a: 0,
            b: 0,
            old_digp: HashMap::new(),
            new_digp: BTreeMap::new(),
            actors: vec![],
            knot_uid: HashMap::new(),
            owner_uid: HashMap::new(),
            leashed: vec![],
            players: HashMap::new(),
            counts: Counts::default(),
            notes: vec![],
        };
        // 独自バイオームの番号（karo-server が <ワールド>/karo-biome-ids.txt に残したもの。src/game/bp/biome.rs）。BDS はこれでチャンクのバイオームを読む
        if let Some(t) = crate::game::bp::biome::saved_table(world) {
            ex.replace.entry(b"BiomeIdsTable".to_vec()).or_insert(Some(crate::game::bp::biome::table_bytes(&t)));
        }
        // karo のプレイヤー（players/*.dat）: identity と、online（XUID がある）か
        let mut karo_players: Vec<(String, bool, Compound, String)> = vec![];
        // スクリプトの動的プロパティ（<ワールド>/script/dynamic_properties.json、src/script/store.rs）
        let (dp_world, mut dp_players) = script_props(world, &mut ex);
        if let Ok(rd) = std::fs::read_dir(world.join("players")) {
            let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "dat")).collect();
            files.sort();
            for p in files {
                let stem = p.file_stem().unwrap().to_string_lossy().to_string();
                let Some(c) = std::fs::read(&p).ok().and_then(|b| read_nbt(&b)) else {
                    ex.notes.push(format!("プレイヤー {stem}: 読めない"));
                    ex.counts.players_skipped += 1;
                    continue;
                };
                // Xbox（XUID がある）は player_<MsaId = identity>、オフラインは player_<client data の SelfSignedId>
                let online = !stem.starts_with("name-") && stem.chars().all(|c| c.is_ascii_digit());
                let id = match (online, c.str("KaroIdentity"), c.str("KaroSelfSignedId")) {
                    (true, Some(i), _) if !i.is_empty() => i.to_string(),
                    (true, _, _) => identity_from_xuid(&stem),
                    (false, _, Some(s)) if !s.is_empty() => s.to_string(),
                    _ => {
                        ex.notes.push(format!("プレイヤー {stem}: XUID も SelfSignedId も無い（古い karo の保存）ので書かない"));
                        ex.counts.players_skipped += 1;
                        continue;
                    }
                };
                karo_players.push((id, online, c, stem));
            }
        }
        let wanted: HashSet<String> = karo_players.iter().map(|p| format!("player_{}", p.0)).collect();
        // globals を 1 度流し読み
        let mut max_a = 0u32;
        let mut link: HashMap<String, String> = HashMap::new(); // player_<id> → ServerId
        let mut need_server: HashSet<String> = HashSet::new();
        let mut server_old: HashMap<String, Vec<u8>> = HashMap::new();
        let mut ticking_old: Vec<(Vec<u8>, String, i32)> = vec![];
        let mut single: HashMap<&'static str, Vec<u8>> = HashMap::new();
        // karo-server が取り込んだ BDS のエンティティ（絵画・結び目。src/game/mobs/hanging.rs）: 元の actorprefix を消し、digp から外す
        let taken: HashSet<Vec<u8>> = std::fs::read_to_string(world.join(crate::game::mobs::hanging::TAKEN_FILE))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                (l.len() == 16).then(|| (0..8).filter_map(|i| u8::from_str_radix(&l[i * 2..i * 2 + 2], 16).ok()).collect::<Vec<u8>>()).filter(|v| v.len() == 8)
            })
            .collect();
        let mut g = kwf::GlobalsReader::open(world)?;
        while let Some((k, v)) = g.next_entry()? {
            if k.len() == 19 && k.starts_with(b"actorprefix") {
                max_a = max_a.max(u32::from_be_bytes(k[11..15].try_into().unwrap()));
                if taken.contains(&k[11..]) {
                    ex.replace.insert(k, None);
                    ex.counts.taken_removed += 1;
                }
            } else if k.starts_with(b"digp") {
                let v = if taken.is_empty() {
                    v
                } else {
                    let f: Vec<u8> = v.chunks_exact(8).filter(|sk| !taken.contains(*sk)).flatten().copied().collect();
                    if f.len() != v.len() {
                        ex.replace.insert(k.clone(), (!f.is_empty()).then(|| f.clone()));
                    }
                    f
                };
                if !v.is_empty() {
                    ex.old_digp.insert(k, v);
                }
            } else if k.starts_with(b"player_server_") {
                let ks = String::from_utf8_lossy(&k).into_owned();
                if need_server.contains(&ks) {
                    server_old.insert(ks, v);
                }
            } else if k.starts_with(b"player_") {
                let ks = String::from_utf8_lossy(&k).into_owned();
                if wanted.contains(&ks) {
                    if let Some(sid) = read_nbt(&v).and_then(|c| c.str("ServerId").map(String::from)) {
                        need_server.insert(sid.clone());
                        link.insert(ks, sid);
                    }
                }
            } else if k.starts_with(b"tickingarea_") {
                if let Some(c) = read_nbt(&v) {
                    ticking_old.push((k, c.str("Name").unwrap_or("").to_string(), c.int("Dimension").unwrap_or(0) as i32));
                }
            } else {
                for name in ["scoreboard", "TheEnd", "mobevents", "WorldClocks", "DynamicProperties"] {
                    if k == name.as_bytes() {
                        single.insert(name, v.clone());
                    }
                }
            }
        }
        // level.dat
        let ld = std::fs::read(world.join("level.dat")).map_err(|e| format!("{}: {e}（level.dat が要る）", world.join("level.dat").display()))?;
        if ld.len() < 8 {
            return Err("level.dat が短い".into());
        }
        let mut level = read_nbt(&ld[8..]).ok_or("level.dat を読めない")?;
        let wsc = level.int("worldStartCount").unwrap_or(0xffff_ffff) as u32;
        // 新しいエンティティの番号: BDS が次に使う数（!worldStartCount + 1）と、今ある actorprefix の最大 + 1 の大きいほう
        ex.a = next_ascii((!wsc).wrapping_add(1).max(max_a.wrapping_add(1)).max(1));
        ex.b = 0;
        // BDS が次に起きたとき（worldStartCount を 1 減らす）に、ex.a より後の数を使うように
        level.insert("worldStartCount", Value::Long((!ex.a) as i64));

        // プレイヤー
        for (id, online, c, stem) in karo_players {
            let key = format!("player_{id}");
            let (sid, base) = match link.get(&key) {
                Some(sid) => (sid.clone(), server_old.get(sid).cloned()),
                None => (format!("player_server_{}", uuid_v3(format!("karo-server:{id}").as_bytes())), None),
            };
            let mut base_c = match &base {
                Some(b) => match read_nbt(b) {
                    Some(bc) => {
                        if to_bytes(&bc) != *b {
                            // 文字列が UTF-8 でないなど、読んで書き直すと変わる（変わった所は警告だけ）
                            ex.counts.lossy_players += 1;
                        }
                        ex.counts.players_merged += 1;
                        bc
                    }
                    None => {
                        ex.notes.push(format!("{sid}: 元の記録を読めないので karo の分だけで書く"));
                        ex.counts.players_new += 1;
                        Compound::new()
                    }
                },
                None => {
                    ex.counts.players_new += 1;
                    Compound::new()
                }
            };
            if base.is_none() {
                // karo が BDS の記録から始めた人は、その UniqueID のまま（飼っている動物の OwnerNew がこの数）
                let uid = match c.int("UniqueID") {
                    Some(u) => u,
                    None => {
                        let (a, b) = ex.alloc();
                        unique_id(a, b)
                    }
                };
                base_c.insert("UniqueID", Value::Long(uid));
                base_c.insert("definitions", Value::List(8, vec![Value::String("+minecraft:player".into())]));
                let mut m = Compound::new();
                m.insert(if online { "MsaId" } else { "SelfSignedId" }, Value::String(id.clone()));
                m.insert("ServerId", Value::String(sid.clone()));
                ex.replace.insert(key.into_bytes(), Some(to_bytes(&m)));
            }
            // karo で飼い慣らした動物の OwnerNew（XUID・名前からの数）→ この人の UniqueID
            if c.int("UniqueID").is_none() {
                if let Some(uid) = base_c.int("UniqueID") {
                    let (xuid, name) = match stem.strip_prefix("name-") {
                        Some(n) => ("", n),
                        None => (stem.as_str(), ""),
                    };
                    ex.owner_uid.insert(crate::game::mobs::tame::owner_key_of(xuid, name), uid);
                }
            }
            merge_player(&mut base_c, &c);
            if let Some(dp) = dp_players.remove(&stem) {
                ex.counts.dynprops += merge_dynprops(&mut base_c, dp);
            }
            ex.players.insert(sid, base_c);
        }
        for (sid, c) in std::mem::take(&mut ex.players) {
            ex.replace.insert(sid.into_bytes(), Some(to_bytes(&c)));
        }

        for (stem, _) in dp_players {
            ex.notes.push(format!("動的プロパティ: プレイヤー {stem} の .dat が無い（または書かない）ので、その人の分は書かない"));
        }
        // ワールドの動的プロパティ: 元の DynamicProperties に重ねる（karo は元を読んでいないので、消したものは分からない）
        if !dp_world.is_empty() {
            let mut base = Compound::new();
            base.insert("DynamicProperties", Value::Compound(single.get("DynamicProperties").and_then(|b| read_nbt(b)).unwrap_or_default()));
            ex.counts.dynprops += merge_dynprops(&mut base, dp_world);
            if let Some(Value::Compound(c)) = base.get("DynamicProperties") {
                ex.replace.insert(b"DynamicProperties".to_vec(), Some(to_bytes(c)));
            }
        }

        // 地図
        if let Ok(rd) = std::fs::read_dir(world.join("maps")) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if let Some(id) = name.strip_prefix("map_").and_then(|r| r.strip_suffix(".dat")).and_then(|v| v.parse::<i64>().ok()) {
                    let b = std::fs::read(e.path())?;
                    if read_nbt(&b).is_none() {
                        ex.notes.push(format!("{name}: 読めない"));
                        continue;
                    }
                    ex.replace.insert(format!("map_{id}").into_bytes(), Some(b));
                    ex.counts.maps += 1;
                }
            }
        }

        // karo-state.json
        if let Some(j) = std::fs::read(world.join("karo-state.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) {
            ex.state(&j, &mut level, &single, &ticking_old);
        }
        // 独自の次元の名前と番号（<ワールド>/dims.json → DimensionNameIdTable。BDS 1.26.66 が書く形: {entries: {名前: int}}）
        let dims = crate::game::dim::load_table(world);
        if !dims.is_empty() {
            let mut entries = Compound::new();
            for (n, d) in &dims {
                // 次元ごとのキー（{data:{LimboEntities:[]}}）は書かない（元にあればそのまま、無ければ BDS が作る）
                entries.insert(n.clone(), Value::Int(*d));
            }
            ex.replace.insert(b"DimensionNameIdTable".to_vec(), Some(to_bytes(&Compound::new().with("entries", Value::Compound(entries)))));
        }
        let body = to_bytes(&level);
        let mut out = ld[..4].to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        ex.level_dat = Some(out);

        // 落ちている物・経験値
        if let Some(root) = std::fs::read(world.join("handoff-entities.nbt")).ok().and_then(|b| read_nbt(&b)) {
            if let Some(Value::List(_, l)) = root.get("Entities") {
                for v in l {
                    if let Value::Compound(c) = v {
                        if let Some((pos, e)) = ground_entity(c) {
                            ex.add_actor(pos, e);
                            ex.counts.ground += 1;
                        }
                    }
                }
            }
        }
        Ok(ex)
    }

    fn alloc(&mut self) -> (u32, u32) {
        self.b = next_ascii(self.b.wrapping_add(1));
        if self.b == 0 {
            self.a = next_ascii(self.a.wrapping_add(1));
            self.b = next_ascii(1);
        }
        (self.a, self.b)
    }

    /// エンティティ 1 つを actorprefix にして、チャンクの digp に足す。
    fn add_actor(&mut self, pos: ChunkPos, mut c: Compound) {
        let (a, b) = self.alloc();
        let mut sk = a.to_be_bytes().to_vec();
        sk.extend_from_slice(&b.to_be_bytes());
        if c.str("identifier") == Some("minecraft:leash_knot") {
            if let Some(old) = c.int("UniqueID") {
                self.knot_uid.insert(old, unique_id(a, b));
            }
        }
        c.insert("UniqueID", Value::Long(unique_id(a, b)));
        let skey = String::from_utf8(sk.clone()).expect("0x80 未満");
        let mut esk = Compound::new();
        esk.insert("StorageKey", Value::String(skey));
        let mut ic = c.compound("internalComponents").cloned().unwrap_or_default();
        ic.insert("EntityStorageKeyComponent", Value::Compound(esk));
        c.insert("internalComponents", Value::Compound(ic));
        fill_definitions(&mut c);
        let mut k = b"actorprefix".to_vec();
        k.extend_from_slice(&sk);
        if c.int("LeasherID").is_some_and(|l| l != -1) {
            self.leashed.push((self.actors.len(), c.clone()));
        }
        self.actors.push((k, to_bytes(&c)));
        let mut dk = b"digp".to_vec();
        dk.extend_from_slice(&pos.key_prefix());
        self.new_digp.entry(dk).or_default().extend_from_slice(&sk);
        self.counts.entities += 1;
    }

    /// チャンクの 0x32（古い形のエンティティ）を actorprefix へ移す。
    pub fn chunk_entities(&mut self, pos: ChunkPos, raw: &[u8]) {
        let list = super::source::read_block_entities(raw);
        if list.is_empty() {
            return;
        }
        self.counts.entity_chunks += 1;
        for mut c in list {
            if let Some(uid) = c.int("OwnerNew").and_then(|o| self.owner_uid.get(&o).copied()) {
                c.insert("OwnerNew", Value::Long(uid));
            }
            self.add_actor(pos, c);
        }
    }

    /// karo-state.json → level.dat・globals
    fn state(&mut self, j: &serde_json::Value, level: &mut Compound, single: &HashMap<&'static str, Vec<u8>>, ticking_old: &[(Vec<u8>, String, i32)]) {
        // 時刻（level.dat の Time と WorldClocks の地上の時計）
        if let Some(t) = j["time"].as_i64() {
            level.insert("Time", Value::Long(t));
            let mut wc = single.get("WorldClocks").and_then(|b| read_nbt(b)).unwrap_or_default();
            let mut clocks = match wc.get("clocks") {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            let mut found = false;
            for v in clocks.iter_mut() {
                if let Value::Compound(c) = v {
                    if c.str("Name") == Some("minecraft:overworld") {
                        c.insert("Time", Value::Int(t.clamp(i32::MIN as i64, i32::MAX as i64) as i32));
                        found = true;
                    }
                }
            }
            if !found {
                clocks.push(Value::Compound(
                    Compound::new()
                        .with("IsPaused", Value::Byte(0))
                        .with("Name", Value::String("minecraft:overworld".into()))
                        .with("Time", Value::Int(t.clamp(i32::MIN as i64, i32::MAX as i64) as i32)),
                ));
            }
            wc.insert("clocks", Value::List(10, clocks));
            self.replace.insert(b"WorldClocks".to_vec(), Some(to_bytes(&wc)));
        }
        // 天気
        let w = &j["weather"];
        if w.is_object() {
            let rain = w["rain"].as_bool().unwrap_or(false);
            let thunder = w["thunder"].as_bool().unwrap_or(false);
            let timer = w["timer"].as_i64().unwrap_or(24000) as i32;
            level.insert("rainLevel", Value::Float(if rain { 1.0 } else { 0.0 }));
            level.insert("rainTime", Value::Int(timer));
            level.insert("lightningLevel", Value::Float(if thunder { 1.0 } else { 0.0 }));
            level.insert("lightningTime", Value::Int(timer));
        }
        if let Some(d) = j["difficulty"].as_i64() {
            level.insert("Difficulty", Value::Int(d as i32));
        }
        if let Some(a) = j["spawn"].as_array().filter(|a| a.len() == 3) {
            for (i, k) in ["SpawnX", "SpawnY", "SpawnZ"].iter().enumerate() {
                level.insert(*k, Value::Int(a[i].as_i64().unwrap_or(0) as i32));
            }
        }
        // ゲームルール（level.dat の小文字の名前。真偽は Byte、数は Int）
        if let Some(m) = j["gamerules"].as_object() {
            for (k, v) in m {
                let k = k.to_ascii_lowercase();
                let val = match v {
                    serde_json::Value::Bool(b) => Value::Byte(*b as i8),
                    serde_json::Value::Number(n) => Value::Int(n.as_f64().unwrap_or(0.0) as i32),
                    _ => continue,
                };
                level.insert(k, val);
            }
        }
        // mobevents（元に重ねる）
        if let Some(m) = j["mob_events"].as_object().filter(|m| !m.is_empty()) {
            let mut c = single.get("mobevents").and_then(|b| read_nbt(b)).unwrap_or_default();
            for (k, v) in m {
                if let Some(b) = v.as_bool() {
                    c.insert(k.clone(), Value::Byte(b as i8));
                }
            }
            self.replace.insert(b"mobevents".to_vec(), Some(to_bytes(&c)));
        }
        // tickingarea: 同じ名前・次元のものは karo の側で置き換え、新しいものは足す
        if let Some(list) = j["ticking_areas"].as_array() {
            for a in list {
                let name = a["name"].as_str().unwrap_or("").to_string();
                let dim = a["dim"].as_i64().unwrap_or(0) as i32;
                let p = |k: &str| a[k].as_array().map(|x| (x[0].as_i64().unwrap_or(0) as i32, x[1].as_i64().unwrap_or(0) as i32)).unwrap_or((0, 0));
                let (from, to) = (p("from"), p("to"));
                let radius = a["radius"].as_i64().map(|r| r as i32);
                let mut c = Compound::new();
                c.insert("Dimension", Value::Int(dim));
                c.insert("IsCircle", Value::Byte(radius.is_some() as i8));
                let (minx, minz, maxx, maxz) = match radius {
                    Some(r) => ((from.0 - r) * 16, (from.1 - r) * 16, (from.0 + r) * 16, (from.1 + r) * 16),
                    None => (from.0.min(to.0) * 16, from.1.min(to.1) * 16, from.0.max(to.0) * 16, from.1.max(to.1) * 16),
                };
                c.insert("MaxX", Value::Int(maxx));
                c.insert("MaxZ", Value::Int(maxz));
                c.insert("MinX", Value::Int(minx));
                c.insert("MinZ", Value::Int(minz));
                c.insert("Name", Value::String(name.clone()));
                if a["preload"].as_bool().unwrap_or(false) {
                    c.insert("Preload", Value::Byte(1));
                }
                for (k, n, d) in ticking_old {
                    if *n == name && *d == dim {
                        self.replace.insert(k.clone(), None);
                    }
                }
                let key = format!("tickingarea_{}", uuid_v3(format!("karo-tickingarea:{dim}:{name}:{minx}:{minz}").as_bytes()));
                self.replace.insert(key.into_bytes(), Some(to_bytes(&c)));
                self.counts.ticking_areas += 1;
            }
        }
        // スコアボード: 元に重ね、karo の objective（同じ名前は置き換え）と表示を入れる。点の持ち主は名前（偽プレイヤー）
        if let Some(objs) = j["scoreboard"]["objectives"].as_array().filter(|o| !o.is_empty()) {
            let mut sb = single.get("scoreboard").and_then(|b| read_nbt(b)).unwrap_or_default();
            let mut entries = match sb.get("Entries") {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            let mut last = sb.int("LastUniqueID").unwrap_or(0);
            let mut fake: HashMap<String, i64> = HashMap::new();
            for e in &entries {
                if let Value::Compound(c) = e {
                    if let (Some(n), Some(id)) = (c.str("FakePlayerName"), c.int("ScoreboardId")) {
                        fake.insert(n.to_string(), id);
                    }
                }
            }
            let mut objectives = match sb.get("Objectives") {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            for o in objs {
                let name = o["name"].as_str().unwrap_or("").to_string();
                let mut scores = vec![];
                if let Some(s) = o["scores"].as_object() {
                    for (holder, v) in s {
                        let id = *fake.entry(holder.clone()).or_insert_with(|| {
                            last += 1;
                            entries.push(Value::Compound(
                                Compound::new()
                                    .with("FakePlayerName", Value::String(holder.clone()))
                                    .with("IdentityType", Value::Byte(3))
                                    .with("ScoreboardId", Value::Long(last)),
                            ));
                            last
                        });
                        scores.push(Value::Compound(Compound::new().with("Score", Value::Int(v.as_i64().unwrap_or(0) as i32)).with("ScoreboardId", Value::Long(id))));
                    }
                }
                let oc = Compound::new()
                    .with("Criteria", Value::String(o["criteria"].as_str().unwrap_or("dummy").to_string()))
                    .with("DisplayName", Value::String(o["display"].as_str().unwrap_or("").to_string()))
                    .with("Name", Value::String(name.clone()))
                    .with("Scores", Value::List(10, scores));
                objectives.retain(|x| !matches!(x, Value::Compound(c) if c.str("Name") == Some(name.as_str())));
                objectives.push(Value::Compound(oc));
                self.counts.objectives += 1;
            }
            let mut display = match sb.get("DisplayObjectives") {
                Some(Value::List(_, l)) => l.clone(),
                _ => vec![],
            };
            if let Some(d) = j["scoreboard"]["display"].as_object() {
                for (slot, v) in d {
                    if let (Some(o), Some(s)) = (v[0].as_str(), v[1].as_i64()) {
                        display.retain(|x| !matches!(x, Value::Compound(c) if c.str("Name") == Some(slot.as_str())));
                        display.push(Value::Compound(
                            Compound::new().with("Name", Value::String(slot.clone())).with("ObjectiveName", Value::String(o.to_string())).with("SortOrder", Value::Byte(s as i8)),
                        ));
                    }
                }
            }
            if sb.get("Criteria").is_none() {
                sb.insert("Criteria", Value::List(10, vec![]));
            }
            sb.insert("DisplayObjectives", Value::List(10, display));
            sb.insert("Entries", Value::List(10, entries));
            sb.insert("LastUniqueID", Value::Long(last));
            sb.insert("Objectives", Value::List(10, objectives));
            self.replace.insert(b"scoreboard".to_vec(), Some(to_bytes(&sb)));
        }
        // エンダードラゴン戦
        let ef = &j["end_fight"];
        if ef.is_object() && (ef["killed"].as_bool() == Some(true) || ef["gateways"].as_u64().unwrap_or(0) > 0 || single.contains_key("TheEnd")) {
            let mut te = single.get("TheEnd").and_then(|b| read_nbt(b)).unwrap_or_default();
            let mut data = te.compound("data").cloned().unwrap_or_default();
            let mut df = data.compound("DragonFight").cloned().unwrap_or_default();
            let killed = ef["killed"].as_bool().unwrap_or(false);
            let opened = ef["gateways"].as_u64().unwrap_or(0) as usize;
            // 開けていないゲートウェイの番号（BDS は 0〜19 を混ぜて並べ、前から開ける）
            let mut gw: Vec<Value> = match df.get("Gateways") {
                Some(Value::List(_, l)) if !l.is_empty() => l.clone(),
                _ => (0..20).map(Value::Int).collect(),
            };
            // 元の並びから、karo で開けた数のぶん（20 − 残り − すでに開いていた数）を前から外す
            let already = 20usize.saturating_sub(gw.len());
            let drop = opened.saturating_sub(already).min(gw.len());
            gw.drain(..drop);
            if df.get("DragonFightVersion").is_none() {
                df.insert("DragonFightVersion", Value::Byte(0));
            }
            df.insert("DragonKilled", Value::Byte(killed as i8));
            // karo のドラゴンは保存しない（BDS は人が来たら出し直す）
            df.insert("DragonSpawned", Value::Byte(0));
            df.insert("DragonUUID", Value::Long(-1));
            df.insert("Gateways", Value::List(3, gw));
            if df.get("IsRespawning").is_none() {
                df.insert("IsRespawning", Value::Byte(0));
            }
            df.insert("PreviouslyKilled", Value::Byte((killed || df.int("PreviouslyKilled") == Some(1)) as i8));
            data.insert("DragonFight", Value::Compound(df));
            if data.get("LimboEntities").is_none() {
                data.insert("LimboEntities", Value::List(10, vec![]));
            }
            te.insert("data", Value::Compound(data));
            self.replace.insert(b"TheEnd".to_vec(), Some(to_bytes(&te)));
        }
        if j["raids"].as_array().is_some_and(|r| !r.is_empty()) {
            self.notes.push("続いている襲撃（karo-state.json の raids）は BDS へ書かない（BDS の村の記録に合わせられない）".into());
        }
    }

    /// 最後に重ねる記録（actorprefix と digp。元の digp に足す）。キーの順。
    pub fn overlay(&mut self) -> Vec<(Vec<u8>, Vec<u8>)> {
        // 結び目につないだモブの LeasherID を、書いた結び目の UniqueID へ（結び目が無ければ外す）
        for (i, mut c) in std::mem::take(&mut self.leashed) {
            let old = c.int("LeasherID").unwrap_or(-1);
            let new = self.knot_uid.get(&old).copied().unwrap_or(-1);
            c.insert("LeasherID", Value::Long(new));
            self.actors[i].1 = to_bytes(&c);
        }
        let mut out: Vec<(Vec<u8>, Vec<u8>)> = std::mem::take(&mut self.actors);
        for (k, add) in std::mem::take(&mut self.new_digp) {
            let mut v = self.old_digp.get(&k).cloned().unwrap_or_default();
            v.extend_from_slice(&add);
            out.push((k, v));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

/// BDS の UniqueID（StorageKey の上 4 バイト a・下 4 バイト b から。BDS 1.26.66 が書いた形: -(a<<32)+b）
pub fn unique_id(a: u32, b: u32) -> i64 {
    (-(a as i64) << 32) + b as i64
}

/// karo の players/*.dat の欄を、BDS の player_server_ の NBT へ重ねる。
/// abilities は中の欄だけ、Attributes は名前ごとに Current（無ければ足す）。ほかは置き換え（エンダーチェストなど karo に無い欄は元のまま）。
/// パック → キー → 値（BDS の DynamicProperties の中身。1.26.66 で確かめた形: 真偽は Byte・数は Double・文字は String・ベクトルは Float 3 つの List）
type DynProps = BTreeMap<String, Vec<(String, Value)>>;

/// `<ワールド>/script/dynamic_properties.json` を読む。持ち主 "" はワールド、プレイヤーの id は player_ids から
/// players/ の名前（xuid か name-名前）へ。モブの id は karo の中だけの番号なので書かない（注意に出す）。
fn script_props(world: &Path, ex: &mut Exporter) -> (DynProps, HashMap<String, DynProps>) {
    let mut w = DynProps::new();
    let mut pl: HashMap<String, DynProps> = HashMap::new();
    let Some(j) = std::fs::read(world.join("script").join("dynamic_properties.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
        return (w, pl);
    };
    let mut who: HashMap<String, String> = HashMap::new();
    for (k, v) in j["player_ids"].as_object().into_iter().flatten() {
        if let Some(id) = v.as_str() {
            let stem = match k.strip_prefix("name:") {
                Some(n) => format!("name-{n}"),
                None => k.clone(),
            };
            who.insert(id.to_string(), stem);
        }
    }
    let mut skipped = 0usize;
    for (pack, owners) in j["packs"].as_object().into_iter().flatten() {
        for (owner, kv) in owners.as_object().into_iter().flatten() {
            let dst = if owner.is_empty() {
                &mut w
            } else if let Some(stem) = who.get(owner) {
                pl.entry(stem.clone()).or_default()
            } else {
                skipped += kv.as_object().map(|o| o.len()).unwrap_or(0);
                continue;
            };
            let list = dst.entry(pack.clone()).or_default();
            for (k, v) in kv.as_object().into_iter().flatten() {
                let nv = match v {
                    serde_json::Value::Bool(b) => Value::Byte(*b as i8),
                    serde_json::Value::Number(n) => Value::Double(n.as_f64().unwrap_or(0.0)),
                    serde_json::Value::String(s) => Value::String(s.clone()),
                    serde_json::Value::Object(o) => match o.get("v").and_then(|a| a.as_array()) {
                        Some(a) if a.len() == 3 => Value::List(5, a.iter().map(|x| Value::Float(x.as_f64().unwrap_or(0.0) as f32)).collect()),
                        _ => continue,
                    },
                    _ => continue,
                };
                list.push((k.clone(), nv));
            }
        }
    }
    if skipped > 0 {
        ex.notes.push(format!("動的プロパティ: プレイヤーでないエンティティの分 {skipped} 件は書かない（karo の id は BDS のエンティティにつながらない）"));
    }
    (w, pl)
}

/// c の DynamicProperties にパックごとに重ねる。書いた数を返す。
fn merge_dynprops(c: &mut Compound, dp: DynProps) -> usize {
    let mut root = c.compound("DynamicProperties").cloned().unwrap_or_default();
    let mut n = 0;
    for (pack, kv) in dp {
        let mut pc = root.compound(&pack).cloned().unwrap_or_default();
        for (k, v) in kv {
            pc.insert(&k, v);
            n += 1;
        }
        root.insert(&pack, Value::Compound(pc));
    }
    c.insert("DynamicProperties", Value::Compound(root));
    n
}

fn merge_player(base: &mut Compound, k: &Compound) {
    for (name, v) in &k.0 {
        match name.as_str() {
            "KaroIdentity" | "KaroSelfSignedId" => {}
            "abilities" => {
                let mut a = base.compound("abilities").cloned().unwrap_or_default();
                if let Value::Compound(kc) = v {
                    for (n, x) in &kc.0 {
                        a.insert(n.clone(), x.clone());
                    }
                }
                base.insert("abilities", Value::Compound(a));
            }
            "Attributes" => {
                let mut list = match base.get("Attributes") {
                    Some(Value::List(_, l)) => l.clone(),
                    _ => vec![],
                };
                if let Value::List(_, kl) = v {
                    for ka in kl {
                        let Value::Compound(ka) = ka else { continue };
                        let Some(n) = ka.str("Name") else { continue };
                        let cur = ka.get("Current").cloned().unwrap_or(Value::Float(0.0));
                        match list.iter_mut().find(|x| matches!(x, Value::Compound(c) if c.str("Name") == Some(n))) {
                            Some(Value::Compound(c)) => {
                                c.insert("Current", cur);
                            }
                            _ => {
                                let f = |k: &str, d: f32| match ka.get(k) {
                                    Some(Value::Float(x)) => *x,
                                    _ => d,
                                };
                                list.push(Value::Compound(
                                    Compound::new()
                                        .with("Base", Value::Float(f("Base", 0.0)))
                                        .with("Current", cur)
                                        .with("DefaultMax", Value::Float(f("Max", f32::MAX)))
                                        .with("DefaultMin", Value::Float(f("Min", 0.0)))
                                        .with("Name", Value::String(n.to_string())),
                                ));
                            }
                        }
                    }
                }
                base.insert("Attributes", Value::List(10, list));
            }
            // karo は効果が無いと書かない → 元の効果も消す
            _ => {
                base.insert(name.clone(), v.clone());
            }
        }
    }
    if k.get("ActiveEffects").is_none() {
        base.0.retain(|(n, _)| n != "ActiveEffects");
    }
    // BDS の持ち物は 36 マス・防具 4（+体 1）・左手 1。karo の Inventory は物のある所だけなので、空きを埋める
    pad_slots(base, "Inventory", 36, true);
}

/// 持ち物の並びを、BDS と同じく全部のマス（空きは Count 0・Name ""）にする。
fn pad_slots(c: &mut Compound, key: &str, n: usize, slotted: bool) {
    let Some(Value::List(_, l)) = c.get(key) else { return };
    let mut by: Vec<Option<Value>> = vec![None; n];
    for (i, v) in l.iter().enumerate() {
        if let Value::Compound(x) = v {
            let s = if slotted { x.int("Slot").unwrap_or(i as i64) as usize } else { i };
            if s < n {
                by[s] = Some(v.clone());
            }
        }
    }
    let list = by
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            v.unwrap_or_else(|| {
                Value::Compound(
                    Compound::new()
                        .with("Count", Value::Byte(0))
                        .with("Damage", Value::Short(0))
                        .with("Name", Value::String(String::new()))
                        .with("Slot", Value::Byte(i as i8))
                        .with("WasPickedUp", Value::Byte(0)),
                )
            })
        })
        .collect();
    c.insert(key, Value::List(10, list));
}

/// handoff-entities.nbt の 1 つ（落ちている物・経験値）を BDS のエンティティにする。
fn ground_entity(c: &Compound) -> Option<(ChunkPos, Compound)> {
    let p = floats(c, "Pos").filter(|p| p.len() == 3)?;
    let dim = c.int("DimensionId").unwrap_or(0) as i32;
    let pos = ChunkPos { x: (p[0].floor() as i32) >> 4, z: (p[2].floor() as i32) >> 4, dim };
    let mut e = Compound::new();
    match c.str("Kind")? {
        "item" => {
            let mut it = c.compound("Item")?.clone();
            it.0.retain(|(n, _)| n != "Slot");
            e.insert("Age", Value::Short(c.int("Age").unwrap_or(0).clamp(0, i16::MAX as i64) as i16));
            e.insert("Health", Value::Short(5));
            e.insert("Item", Value::Compound(it));
            e.insert("Motion", f3(floats(c, "Motion").filter(|m| m.len() == 3).map(|m| [m[0], m[1], m[2]]).unwrap_or([0.0; 3])));
            e.insert("OwnerID", Value::Long(-1));
            e.insert("OwnerNew", Value::Long(-1));
            e.insert("Pos", f3([p[0], p[1], p[2]]));
            e.insert("Rotation", Value::List(5, vec![Value::Float(0.0), Value::Float(0.0)]));
            e.insert("Tags", Value::List(8, vec![]));
            e.insert("definitions", Value::List(8, vec![]));
            e.insert("identifier", Value::String("minecraft:item".into()));
        }
        "orb" => {
            e.insert("Motion", f3([0.0; 3]));
            e.insert("OwnerNew", Value::Long(-1));
            e.insert("Pos", f3([p[0], p[1], p[2]]));
            e.insert("Rotation", Value::List(5, vec![Value::Float(0.0), Value::Float(0.0)]));
            e.insert("Tags", Value::List(8, vec![]));
            e.insert("definitions", Value::List(8, vec![Value::String("+minecraft:xp_orb".into())]));
            e.insert("experience value", Value::Int(c.int("Value").unwrap_or(1) as i32));
            e.insert("identifier", Value::String("minecraft:xp_orb".into()));
        }
        _ => return None,
    }
    Some((pos, e))
}

// ---- 中身の読み比べ（karo-world diff）: 書き出した LevelDB と、BDS が開いて保存した LevelDB を、意味で比べる ----

/// キーを並べ替えた 1 行の文字列（比べる用）。drop の欄は外す。
fn canon(v: &Value, drop: &[&str]) -> String {
    match v {
        Value::Compound(c) => {
            let mut kv: Vec<(&String, &Value)> = c.0.iter().filter(|(k, _)| !drop.contains(&k.as_str())).map(|(k, v)| (k, v)).collect();
            kv.sort_by(|a, b| a.0.cmp(b.0));
            let parts: Vec<String> = kv.iter().map(|(k, v)| format!("{k}:{}", canon(v, drop))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::List(_, l) => format!("[{}]", l.iter().map(|x| canon(x, drop)).collect::<Vec<_>>().join(",")),
        other => nbt_text(other),
    }
}

/// ブロック状態の NBT → 名前と状態（version を除く）の番号
fn state_key(b: &[u8], cache: &mut HashMap<Vec<u8>, u32>, names: &mut Vec<String>, index: &mut HashMap<String, u32>) -> u32 {
    if let Some(&i) = cache.get(b) {
        return i;
    }
    let s = match read_nbt(b) {
        Some(c) => format!("{}{}", c.str("name").unwrap_or("?"), c.get("states").map(|v| canon(v, &[])).unwrap_or_default()),
        None => "?".into(),
    };
    let i = *index.entry(s.clone()).or_insert_with(|| {
        names.push(s);
        (names.len() - 1) as u32
    });
    cache.insert(b.to_vec(), i);
    i
}

/// 1 つの DB の中身を、比べやすい形にまとめる。
#[derive(Default)]
pub struct WorldSummary {
    /// (チャンク, サブチャンク y) → ブロック（レイヤー 0・1 の 4096 個ずつの名前と状態）のハッシュ
    pub subs: HashMap<(ChunkPos, i8), u64>,
    /// (次元, 位置) → ブロックエンティティ（キーを並べた文字列）
    pub bes: HashMap<(i32, [i32; 3]), String>,
    /// (次元, identifier と名前) → 数
    pub entities: BTreeMap<(i32, String), usize>,
    /// player_server_<…> → 位置・次元・持ち物など
    pub players: BTreeMap<String, String>,
    pub maps: BTreeMap<String, u64>,
    pub globals: BTreeMap<String, String>,
}

fn hash64(b: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

fn unpack(words: &[u32], bits: u8, i: usize) -> usize {
    if bits == 0 {
        return 0;
    }
    let per = 32 / bits as usize;
    ((words[i / per] >> ((i % per) * bits as usize)) & ((1u32 << bits) - 1)) as usize
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn items_text(v: Option<&Value>) -> String {
    let Some(Value::List(_, l)) = v else { return "-".into() };
    let mut out = vec![];
    for (i, x) in l.iter().enumerate() {
        if let Value::Compound(c) = x {
            let n = c.str("Name").unwrap_or("");
            let cnt = c.int("Count").unwrap_or(0);
            if n.is_empty() || cnt == 0 {
                continue;
            }
            let slot = c.int("Slot").unwrap_or(i as i64);
            out.push(format!("{slot}:{}x{cnt}", n.trim_start_matches("minecraft:")));
        }
    }
    out.join(" ")
}

fn entity_label(c: &Compound) -> String {
    let ident = c.str("identifier").unwrap_or("?").to_string();
    match c.str("CustomName") {
        Some(n) => format!("{ident} {n:?}"),
        None => ident,
    }
}

impl WorldSummary {
    pub fn read(db: &Path) -> R<Self> {
        use super::leveldb::{DbFilter, DbIter};
        let mut s = WorldSummary::default();
        let (mut cache, mut names, mut index) = (HashMap::new(), vec![], HashMap::new());
        let air_nbt = to_bytes(&Compound::new().with("name", Value::String("minecraft:air".into())).with("states", Value::Compound(Compound::new())));
        let air = state_key(&air_nbt, &mut cache, &mut names, &mut index);
        let mut actors: HashMap<String, String> = HashMap::new();
        let mut digp: HashMap<String, i32> = HashMap::new();
        for r in DbIter::open(db, DbFilter { file: None })? {
            let r = r?;
            if let Some(k) = super::bedrock::parse_chunk_key(&r.key) {
                match k.tag {
                    super::bedrock::TAG_SUBCHUNK => {
                        let Some(sc) = super::bedrock::decode_subchunk(&r.value) else { continue };
                        let mut ids: Vec<u32> = vec![air; 4096 * 2];
                        for (li, l) in sc.layers.iter().take(2).enumerate() {
                            let pal: Vec<u32> = l.palette.iter().map(|p| state_key(p, &mut cache, &mut names, &mut index)).collect();
                            for (i, slot) in ids[li * 4096..(li + 1) * 4096].iter_mut().enumerate() {
                                *slot = pal.get(unpack(&l.words, l.bits(), i)).copied().unwrap_or(air);
                            }
                        }
                        if ids.iter().all(|&x| x == air) {
                            continue;
                        }
                        let bytes: Vec<u8> = ids.iter().flat_map(|x| names[*x as usize].as_bytes().iter().copied().chain([0u8])).collect();
                        s.subs.insert((k.pos, k.sub.unwrap_or(0)), hash64(&bytes));
                    }
                    super::bedrock::TAG_BLOCK_ENTITY => {
                        for c in super::source::read_block_entities(&r.value) {
                            let p = [c.int("x").unwrap_or(0) as i32, c.int("y").unwrap_or(0) as i32, c.int("z").unwrap_or(0) as i32];
                            s.bes.insert((k.pos.dim, p), canon(&Value::Compound(c), &["BlockEntityVersion", "isMovable"]));
                        }
                    }
                    TAG_LEGACY_ENTITY => {
                        for c in super::source::read_block_entities(&r.value) {
                            *s.entities.entry((k.pos.dim, entity_label(&c))).or_default() += 1;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let ks = String::from_utf8_lossy(&r.key).into_owned();
            if r.key.starts_with(b"actorprefix") {
                if let Some(c) = read_nbt(&r.value) {
                    actors.insert(hex(&r.key[11..]), entity_label(&c));
                }
            } else if r.key.starts_with(b"digp") {
                let dim = if r.key.len() >= 16 { i32::from_le_bytes(r.key[12..16].try_into().unwrap()) } else { 0 };
                for id in r.value.chunks_exact(8) {
                    digp.insert(hex(id), dim);
                }
            } else if r.key.starts_with(b"player_server_") {
                if let Some(c) = read_nbt(&r.value) {
                    let pick = |k: &str| c.get(k).map(|v| canon(v, &["WasPickedUp"])).unwrap_or_default();
                    let fx: Vec<i64> = match c.get("ActiveEffects") {
                        Some(Value::List(_, l)) => l.iter().filter_map(|e| if let Value::Compound(e) = e { e.int("Id") } else { None }).collect(),
                        _ => vec![],
                    };
                    let hp = match c.get("Attributes") {
                        Some(Value::List(_, l)) => l
                            .iter()
                            .find_map(|a| match a {
                                Value::Compound(a) if a.str("Name") == Some("minecraft:health") => a.get("Current").or(a.get("Base")).map(|v| canon(v, &[])),
                                _ => None,
                            })
                            .unwrap_or_default(),
                        _ => String::new(),
                    };
                    s.players.insert(
                        ks,
                        format!(
                            "Pos={} Dim={} 体力={hp} 効果={fx:?} タグ {} 個 Lv={} 持ち物[{}] 防具[{}] 左手[{}] エンダーチェスト[{}]",
                            pick("Pos"),
                            pick("DimensionId"),
                            match c.get("Tags") {
                                Some(Value::List(_, l)) => l.len(),
                                _ => 0,
                            },
                            pick("PlayerLevel"),
                            items_text(c.get("Inventory")),
                            items_text(c.get("Armor")),
                            items_text(c.get("Offhand")),
                            items_text(c.get("EnderChestInventory")),
                        ) + &c.get("DynamicProperties").map(|v| format!(" 動的プロパティ{}", canon(v, &[]))).unwrap_or_default(),
                    );
                }
            } else if r.key.starts_with(b"map_") {
                if let Some(Value::ByteArray(b)) = read_nbt(&r.value).as_ref().and_then(|c| c.get("colors")) {
                    s.maps.insert(ks, hash64(b));
                }
            } else if ["scoreboard", "mobevents", "DynamicProperties"].contains(&ks.as_str()) || ks.starts_with("tickingarea_") {
                if let Some(c) = read_nbt(&r.value) {
                    let key = if ks.starts_with("tickingarea_") { format!("tickingarea:{}", c.str("Name").unwrap_or("")) } else { ks };
                    s.globals.insert(key, canon(&Value::Compound(c), &[]));
                }
            } else if ks == "TheEnd" {
                if let Some(df) = read_nbt(&r.value).and_then(|c| c.compound("data").and_then(|d| d.compound("DragonFight")).cloned()) {
                    s.globals.insert(ks, canon(&Value::Compound(df), &["DragonUUID", "DragonSpawned"]));
                }
            }
        }
        // digp にある actorprefix だけ（BDS は digp に無いものを読まない）
        for (id, label) in actors {
            if let Some(&dim) = digp.get(&id) {
                *s.entities.entry((dim, label)).or_default() += 1;
            }
        }
        Ok(s)
    }
}

/// 指定のサブチャンクの、ブロックごとの名前と状態（レイヤー 0 と 1）
fn sub_blocks(db: &Path, want: &[(ChunkPos, i8)]) -> R<HashMap<(ChunkPos, i8), Vec<String>>> {
    use super::leveldb::{DbFilter, DbIter};
    let set: HashSet<(ChunkPos, i8)> = want.iter().copied().collect();
    let mut out = HashMap::new();
    for r in DbIter::open(db, DbFilter { file: None })? {
        let r = r?;
        let Some(k) = super::bedrock::parse_chunk_key(&r.key) else { continue };
        if k.tag != super::bedrock::TAG_SUBCHUNK || !set.contains(&(k.pos, k.sub.unwrap_or(0))) {
            continue;
        }
        let Some(sc) = super::bedrock::decode_subchunk(&r.value) else { continue };
        let mut v = vec!["minecraft:air".to_string(); 8192];
        for (li, l) in sc.layers.iter().take(2).enumerate() {
            let pal: Vec<String> = l
                .palette
                .iter()
                .map(|p| read_nbt(p).map(|c| format!("{}{}", c.str("name").unwrap_or("?"), c.get("states").map(|v| canon(v, &[])).unwrap_or_default())).unwrap_or_default())
                .collect();
            for i in 0..4096 {
                v[li * 4096 + i] = pal.get(unpack(&l.words, l.bits(), i)).cloned().unwrap_or_default();
            }
        }
        out.insert((k.pos, k.sub.unwrap_or(0)), v);
    }
    Ok(out)
}

/// 2 つの DB を意味で比べて、違いの数と例を出す（a = 書き出したもの、b = BDS が開いて保存したもの）。
/// ブロック・ブロックエンティティが残り、プレイヤーと地図が b にあれば true。
pub fn diff(a: &Path, b: &Path, verbose: usize) -> R<bool> {
    let sa = WorldSummary::read(a)?;
    let sb = WorldSummary::read(b)?;
    let mut ok = true;
    let (mut same, mut diffr, mut missing) = (0, 0, 0);
    let mut ex = vec![];
    for (k, h) in &sa.subs {
        match sb.subs.get(k) {
            Some(x) if x == h => same += 1,
            Some(_) => {
                diffr += 1;
                if ex.len() < verbose {
                    ex.push(format!("違う {k:?}"));
                }
            }
            None => {
                missing += 1;
                if ex.len() < verbose {
                    ex.push(format!("無い {k:?}"));
                }
            }
        }
    }
    let only_b = sb.subs.keys().filter(|k| !sa.subs.contains_key(k)).count();
    println!("ブロック（空気でないサブチャンク）: 同じ {same}・違う {diffr}・b に無い {missing}・b にだけある {only_b}");
    for e in &ex {
        println!("  {e}");
    }
    // 違うサブチャンクの中身（ブロックごとの違いを数え、例を出す）
    let want: Vec<(ChunkPos, i8)> = sa.subs.iter().filter(|(k, h)| sb.subs.get(*k).is_some_and(|x| x != *h)).map(|(k, _)| *k).take(verbose.max(1) * 4).collect();
    if !want.is_empty() {
        let da = sub_blocks(a, &want)?;
        let db = sub_blocks(b, &want)?;
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for k in &want {
            let (Some(x), Some(y)) = (da.get(k), db.get(k)) else { continue };
            for i in 0..x.len().min(y.len()) {
                if x[i] != y[i] {
                    *kinds.entry(format!("{} → {}", x[i], y[i])).or_default() += 1;
                }
            }
        }
        println!("  違うブロックの種類（先の {} サブチャンク）:", want.len());
        let mut v: Vec<_> = kinds.into_iter().collect();
        v.sort_by(|p, q| q.1.cmp(&p.1));
        for (k, n) in v.iter().take(verbose.max(5) * 2) {
            println!("    {n:6} {k}");
        }
    }
    ok &= diffr == 0 && missing == 0;
    let (mut same, mut diffr, mut missing) = (0, 0, 0);
    let mut ex = vec![];
    for (k, v) in &sa.bes {
        match sb.bes.get(k) {
            Some(x) if x == v => same += 1,
            Some(x) => {
                diffr += 1;
                if ex.len() < verbose {
                    ex.push(format!("違う {k:?}\n    a {v}\n    b {x}"));
                }
            }
            None => {
                missing += 1;
                if ex.iter().filter(|e: &&String| e.starts_with("無い")).count() < verbose {
                    ex.push(format!("無い {k:?} {v}"));
                }
            }
        }
    }
    let only_b = sb.bes.keys().filter(|k| !sa.bes.contains_key(k)).count();
    println!("ブロックエンティティ: 同じ {same}・違う {diffr}・b に無い {missing}・b にだけある {only_b}");
    for e in &ex {
        println!("  {e}");
    }
    ok &= missing == 0;
    println!("エンティティ（次元・種類・名前ごとの数。a → b。BDS は動かす・消すので数だけ）:");
    let keys: std::collections::BTreeSet<&(i32, String)> = sa.entities.keys().chain(sb.entities.keys()).collect();
    for k in keys {
        let (x, y) = (sa.entities.get(k).copied().unwrap_or(0), sb.entities.get(k).copied().unwrap_or(0));
        println!("  {}{} {}: {x} → {y}", if x == y { " " } else { "*" }, k.0, k.1);
    }
    println!("プレイヤー:");
    for (k, v) in &sa.players {
        match sb.players.get(k) {
            Some(x) if x == v => println!("  同じ {k}"),
            Some(x) => println!("  違う {k}\n    a {v}\n    b {x}"),
            None => {
                println!("  b に無い {k}");
                ok = false;
            }
        }
    }
    let msame = sa.maps.iter().filter(|(k, v)| sb.maps.get(*k) == Some(*v)).count();
    println!("地図: a {}・b で同じ色 {msame}", sa.maps.len());
    ok &= msame == sa.maps.len();
    for (k, v) in &sa.globals {
        match sb.globals.get(k) {
            Some(x) if x == v => println!("同じ {k}"),
            Some(x) => println!("違う {k}\n    a {v}\n    b {x}"),
            None => println!("b に無い {k}"),
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_id_matches_bds() {
        // BDS 1.26.66 が書いた: StorageKey 00000001_00000001 → UniqueID -4294967295、00000001_00000031 → -4294967247
        assert_eq!(unique_id(1, 1), -4294967295);
        assert_eq!(unique_id(1, 0x31), -4294967247);
    }

    #[test]
    fn identity_v3() {
        // 版 3・RFC 4122 の形
        let u = identity_from_xuid("1234");
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "3");
    }

    #[test]
    fn ascii_keys() {
        assert_eq!(next_ascii(0x7f), 0x7f);
        assert_eq!(next_ascii(0x80), 0x100);
        assert_eq!(next_ascii(0x0000_7fff + 1), 0x0001_0000);
    }

    #[test]
    fn definitions_cow() {
        let mut c = Compound::new().with("identifier", Value::String("minecraft:cow".into())).with("definitions", Value::List(8, vec![Value::String("+minecraft:cow".into())]));
        fill_definitions(&mut c);
        assert_eq!(c.get("definitions"), Some(&Value::List(8, vec![Value::String("+minecraft:cow".into()), Value::String("+minecraft:cow_adult".into())])));
    }
}
