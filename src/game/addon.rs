//! 行動パック（behavior pack）の独自ブロック・独自アイテムを、BDS と同じ形でクライアントへ送る（プラグインの仕組み）。
//!
//! - どれを使うか: <ワールド>/world_behavior_packs.json（上ほど優先。BDS の Pack Stack の [00] が先頭）。
//! - どこにあるか: <サーバー>/behavior_packs・development_behavior_packs（KARO_BP_DIRS=a:b で足せる）の、manifest.json を持つフォルダ。
//! - 読むもの: blocks/・items/・item_catalog/・loot_tables/（ブロック・モブのドロップ）・entities/（独自モブ・スポーンエッグ。addon_entities.rs）。スクリプトは読まない。
//! - 起動時に一度だけ読み、BDS と同じ NBT・番号・クリエイティブの並びを作る。読んだ JSON はその場で捨てる。
//!
//! BDS 1.26.66 で確かめた付け方（tools/capture-bds で入室パケットを撮って比べた。PLAN.md「アドオン」）:
//! - ファイルの順は readdir の順（ソートしない・深さ優先）。同じサーバーのフォルダを読めば BDS と同じ順になる。
//! - ブロックの番号（vanilla_block_data.block_id）: 10000 から。パックは優先順、パックの中は readdir の逆順。アイテムの番号は 255 - block_id。
//! - アイテムの番号: バニラの固定の番号（版 2 = None の最大まで）の次から、パックの優先順・readdir の順。
//!   上書きされなかったバニラのデータ定義アイテム（りんご・槍など）はその後ろ、最後にスポーンエッグ。
//! - 同じ名前は上のパックが勝つ（下のパックのものは飛ばす）。

use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::ItemEntry;
pub use serde_json::Value as J;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Pack {
    pub dir: PathBuf,
    pub name: String,
    /// min_engine_version から決まる molang の版（ブロックの molangVersion）
    pub molang: i32,
}

/// 読み込んだ結果（起動時に一度だけ作る）
pub struct Addons {
    pub packs: Vec<Pack>,
    /// サーバーの表に入れるまでのもの（apply で取り出して捨てる。起動後のメモリを小さくするため）
    work: std::sync::Mutex<Option<Work>>,
    /// アイテムの一覧（バニラ + 独自、番号順）。Shared::new が取り出す（take_items）
    items: std::sync::Mutex<Vec<ItemEntry>>,
    /// StartGame の BlockProperties に足すもの。Shared::new が取り出す（take_block_entries）
    entries: std::sync::Mutex<Vec<(String, Compound)>>,
    /// バニラのアイテムで番号が変わったもの（前 → 後）
    pub remap: HashMap<i16, i16>,
    /// CreativeContent の中身（見出しなし）
    pub creative: Vec<u8>,
    /// CraftingData の中身（バニラのものの番号を付け替え、パックのレシピを足したもの。見出しなし）。apply で作る
    pub crafting: std::sync::Mutex<Option<std::sync::Arc<Vec<u8>>>>,
    /// バニラの番号を付け替えただけのもの（apply で使って捨てる）
    crafting_base: std::sync::Mutex<Option<Vec<u8>>>,
    pub load_ms: u128,
    /// 独自モブ（entities/。上のパックが勝つ）と、名前 → 番号
    pub entities: Vec<super::addon_entities::EntityDef>,
    pub entity_index: HashMap<String, usize>,
    /// AvailableActorIdentifiers の中身（独自モブを足したもの。見出しなし）
    pub actor_ids: Option<Vec<u8>>,
    /// 入室時に送る SyncActorProperty（パケットにしたもの。バニラ 13 個のうちパックで上書きされたものは差し替え）
    pub sync_props: Vec<Vec<u8>>,
    /// 独自モブのドロップ表（mobs::tables() が取り出して型にする）
    pub entity_loot: std::sync::Mutex<Option<Vec<(String, J)>>>,
    /// spawn_rules（上のパックが勝つ。mobs::tables() が取り出して型にする。mobs/spawn.rs の Rules::from_bp）
    pub spawn_rules: std::sync::Mutex<Option<Vec<J>>>,
    /// 独自のコンポーネントを持つブロックの状態（rid → コンポーネントと minecraft:tick）。apply で作る。スクリプト（script/host/blockcomp.rs）が読む
    pub block_custom: std::sync::Mutex<HashMap<u32, BlockCustom>>,
}

/// 独自ブロックのある状態の独自コンポーネント（名前, 中身）と minecraft:tick（interval_range, looping）
pub type BlockCustom = (Vec<(String, J)>, Option<([i32; 2], bool)>);

#[derive(Default)]
pub struct Work {
    pub blocks: Vec<super::addon_blocks::Block>,
    /// 独自アイテムの性質（名前 → 性質）
    pub item_props: HashMap<String, super::addon_items::Props>,
    /// ドロップの表（loot のパス → 結果と割合）
    pub loot: HashMap<String, Vec<super::items::Outcome>>,
    pub recipes: Vec<super::addon_recipes::Def>,
}

static ADDONS: std::sync::OnceLock<Option<Addons>> = std::sync::OnceLock::new();

/// 起動時に一度だけ呼ぶ（Shared::new より前）。world が None なら何もしない。
pub fn init(server_root: &Path, world: Option<&Path>) {
    // 読み込みは別のスレッドで行う（glibc はスレッドごとに別の領域から取るので、JSON の跡で本体の領域が
    // 虫食いにならない。終わったら領域ごと返せる。Earth で起動後 +78MB → 計測は PLAN.md）
    let (root, world) = (server_root.to_path_buf(), world.map(|w| w.to_path_buf()));
    let a = std::thread::spawn(move || world.and_then(|w| load(&root, &w))).join().unwrap_or(None);
    let _ = ADDONS.set(a);
}

pub fn get() -> Option<&'static Addons> {
    ADDONS.get().and_then(|a| a.as_ref())
}

/// AvailableActorIdentifiers（独自モブがあれば足したもの）
pub fn actor_identifiers_packet() -> Vec<u8> {
    match get().and_then(|a| a.actor_ids.as_ref()) {
        Some(body) => crate::proto::packets::packet(119, |w| {
            w.bytes(body);
        }),
        None => crate::data::bds_packet(119),
    }
}

/// 入室時の SyncActorProperty（StartGame のすぐ後に送る。BDS と同じ）
pub fn sync_property_packets() -> Vec<Vec<u8>> {
    match get() {
        Some(a) => a.sync_props.clone(),
        None => crate::data::bds_packets_multi(165)
            .into_iter()
            .map(|b| {
                crate::proto::packets::packet(165, |w| {
                    w.bytes(b);
                })
            })
            .collect(),
    }
}

/// CraftingData（独自パックがあれば番号を付け替えたもの）
pub fn crafting_packet() -> Vec<u8> {
    match get().and_then(|a| a.crafting.lock().unwrap().clone()) {
        Some(body) => crate::proto::packets::packet(52, |w| {
            w.bytes(&body);
        }),
        None => crate::data::bds_packet(52),
    }
}

// ---- JSON ----

/// BDS の JSON はコメント（// と /* */）と、末尾のカンマを許す。文字列の中は触らない。
pub fn parse_json(bytes: &[u8]) -> Option<J> {
    let s = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?;
    if let Ok(v) = serde_json::from_str(s) {
        return Some(v);
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == b'"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(c);
            i += 1;
        }
    }
    // 末尾のカンマ（, の後に空白と } か ]）
    let mut o2 = Vec::with_capacity(out.len());
    let mut in_str = false;
    let mut k = 0;
    while k < out.len() {
        let c = out[k];
        if in_str {
            o2.push(c);
            if c == b'\\' && k + 1 < out.len() {
                o2.push(out[k + 1]);
                k += 2;
                continue;
            }
            if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
            o2.push(c);
        } else if c == b',' {
            let mut j = k + 1;
            while j < out.len() && (out[j] as char).is_ascii_whitespace() {
                j += 1;
            }
            if !(j < out.len() && (out[j] == b'}' || out[j] == b']')) {
                o2.push(c);
            }
        } else {
            o2.push(c);
        }
        k += 1;
    }
    serde_json::from_slice(&o2).ok()
}

/// "1.21.130" や [1,21,130] → (1,21,130) を比べられる数に
pub fn version_num(v: &J) -> u64 {
    let parts: Vec<u64> = match v {
        J::String(s) => s.split('.').map(|x| x.trim().parse().unwrap_or(0)).collect(),
        J::Array(a) => a.iter().map(|x| x.as_u64().unwrap_or(0)).collect(),
        _ => vec![],
    };
    let g = |i: usize| parts.get(i).copied().unwrap_or(0);
    g(0) * 1_000_000 + g(1) * 1_000 + g(2)
}

pub const fn ver(a: u64, b: u64, c: u64) -> u64 {
    a * 1_000_000 + b * 1_000 + c
}

/// min_engine_version → molang の版（BDS 1.26.66 で 44 個のパックを作って確かめた表）
pub fn molang_version(mev: u64) -> i32 {
    const T: &[(u64, i32)] = &[
        (ver(1, 21, 100), 13),
        (ver(1, 20, 70), 12),
        (ver(1, 20, 50), 11),
        (ver(1, 20, 40), 10),
        (ver(1, 20, 10), 9),
        (ver(1, 20, 0), 8),
        (ver(1, 19, 60), 7),
        (ver(1, 18, 20), 6),
        (ver(1, 18, 10), 5),
        (ver(1, 17, 40), 4),
        (ver(1, 17, 30), 2),
        (ver(1, 17, 0), 1),
    ];
    T.iter().find(|(v, _)| mev >= *v).map(|(_, m)| *m).unwrap_or(0)
}

/// フォルダを readdir の順・深さ優先で歩き、.json を (相対パス, 中身) で返す（BDS と同じ順）。
fn sort_names() -> bool {
    static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("KARO_BP_SORT").as_deref() == Ok("1"))
}

pub fn walk_json(root: &Path, sub: &str) -> Vec<(PathBuf, J)> {
    let mut paths = vec![];
    fn rec(d: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut ents: Vec<_> = rd.flatten().collect();
        // KARO_BP_SORT=1: ファイル名の順に読む。ふつうは readdir の順（BDS と同じ）だが、それは機（ファイルシステム）ごとに違うので、
        // 入口につなぐ本体どうしでブロック・アイテムの番号（= 一覧のハッシュ）をそろえるときだけ指定する
        if sort_names() {
            ents.sort_by_key(|e| e.file_name());
        }
        for e in ents {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() || (ft.is_symlink() && p.is_dir()) {
                rec(&p, out);
            } else if p.extension().and_then(|x| x.to_str()) == Some("json") {
                out.push(p);
            }
        }
    }
    rec(&root.join(sub), &mut paths);
    // 読んで解釈するのは手分けする（Earth は 1 万個を超え、入れ替えの間の 0.5 秒がこれだった）。返す順番は変えない
    let n = std::thread::available_parallelism().map_or(1, |n| n.get()).min(6).min(paths.len() / 200 + 1);
    let size = paths.len().div_ceil(n).max(1);
    let read = |p: &PathBuf| std::fs::read(p).ok().and_then(|b| parse_json(&b));
    let got: Vec<Option<J>> = std::thread::scope(|s| {
        let hs: Vec<_> = paths.chunks(size).map(|c| s.spawn(move || c.iter().map(read).collect::<Vec<_>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("行動パックの JSON を読むスレッド")).collect()
    });
    let mut out = Vec::with_capacity(paths.len());
    for (p, j) in paths.into_iter().zip(got) {
        match j {
            Some(j) => out.push((p, j)),
            None => eprintln!("アドオン: JSON を読めない {}", p.display()),
        }
    }
    out
}

fn manifest(dir: &Path) -> Option<(String, String, String, u64)> {
    let j = parse_json(&std::fs::read(dir.join("manifest.json")).ok()?)?;
    let h = &j["header"];
    let v = match &h["version"] {
        J::Array(a) => a.iter().map(|x| x.as_i64().unwrap_or(0).to_string()).collect::<Vec<_>>().join("."),
        J::String(s) => s.clone(),
        _ => String::new(),
    };
    let name = h["name"].as_str().unwrap_or("").to_string();
    Some((h["uuid"].as_str()?.to_ascii_lowercase(), v, name, version_num(&h["min_engine_version"])))
}

/// world_behavior_packs.json の順に、置き場所からパックを探す。スクリプト・ストラクチャーが使う（KARO_BP_LIST は見ない）。
pub fn find_packs(server_root: &Path, world: &Path) -> Vec<Pack> {
    find_packs_in(server_root, &world.join("world_behavior_packs.json"))
}

/// 定義（アイテム・ブロック・モブ）を読むパックの一覧。KARO_BP_LIST=<world_behavior_packs.json と同じ形のファイル> があればそれ、無ければワールドの。
/// 入口につないだ本体どうしで、アイテム・ブロックの一覧（catalog）をそろえてロード画面なしで移れるようにする（全部の本体が同じ一覧を持つ）。
/// **スクリプトは見ない**（スクリプトは find_packs = そのワールド自身の一覧。12/16 これを共有して Earth 専用のコマンドが全サーバーで使えてしまった）
pub fn find_packs_defs(server_root: &Path, world: &Path) -> Vec<Pack> {
    let list = std::env::var("KARO_BP_LIST").ok().filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| world.join("world_behavior_packs.json"));
    find_packs_in(server_root, &list)
}

fn find_packs_in(server_root: &Path, list: &Path) -> Vec<Pack> {
    let Some(want) = std::fs::read(list).ok().and_then(|b| parse_json(&b)) else { return vec![] };
    let mut dirs = vec![server_root.join("behavior_packs"), server_root.join("development_behavior_packs")];
    if let Ok(extra) = std::env::var("KARO_BP_DIRS") {
        dirs.extend(extra.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    }
    let mut found: HashMap<String, Vec<(String, PathBuf, String, u64)>> = HashMap::new();
    for d in &dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            if let Some((u, v, name, mev)) = manifest(&p) {
                found.entry(u).or_default().push((v, p, name, mev));
            }
        }
    }
    let mut out = vec![];
    for w in want.as_array().into_iter().flatten() {
        let Some(id) = w["pack_id"].as_str().map(|s| s.to_ascii_lowercase()) else { continue };
        let want_v = match &w["version"] {
            J::Array(a) => a.iter().map(|x| x.as_i64().unwrap_or(0).to_string()).collect::<Vec<_>>().join("."),
            J::String(s) => s.clone(),
            _ => String::new(),
        };
        let Some(cands) = found.get(&id) else {
            eprintln!("アドオン: 行動パック {id} が見つからない（飛ばす）");
            continue;
        };
        let (_, dir, name, mev) = cands.iter().find(|c| c.0 == want_v).unwrap_or(&cands[0]);
        out.push(Pack { dir: dir.clone(), name: name.clone(), molang: molang_version(*mev) });
    }
    out
}

/// "itemGroup.name.x" → "minecraft:itemGroup.name.x"（名前空間の無いものに minecraft: を付ける）
pub fn ns_group(g: &str) -> String {
    if g.is_empty() || g.contains(':') {
        g.to_string()
    } else {
        format!("minecraft:{g}")
    }
}

pub fn f(v: &J, d: f32) -> f32 {
    v.as_f64().map(|x| x as f32).unwrap_or(d)
}

pub fn b(v: &J, d: bool) -> bool {
    v.as_bool().unwrap_or(d)
}

pub fn s(v: &str) -> Value {
    Value::String(v.to_string())
}

pub fn byte(v: bool) -> Value {
    Value::Byte(v as i8)
}

pub fn list_c(v: Vec<Compound>) -> Value {
    Value::List(10, v.into_iter().map(Value::Compound).collect())
}

pub fn list_s<I: IntoIterator<Item = String>>(v: I) -> Value {
    Value::List(8, v.into_iter().map(Value::String).collect())
}

pub fn list_f(v: &[f32]) -> Value {
    Value::List(5, v.iter().map(|x| Value::Float(*x)).collect())
}

pub fn comp(kv: Vec<(&str, Value)>) -> Value {
    Value::Compound(Compound(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect()))
}

fn load(server_root: &Path, world: &Path) -> Option<Addons> {
    let t = std::time::Instant::now();
    let packs = find_packs_defs(server_root, world);
    if packs.is_empty() {
        return None;
    }
    eprintln!("アドオン: 行動パック {} 個（{}）", packs.len(), packs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "));
    let vanilla = crate::data::vanilla_items();
    // ブロック（上のパックから。パックの中は readdir の逆順で番号）
    let mut blocks = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut next_id = 10_000;
    for p in &packs {
        let list = walk_json(&p.dir, "blocks");
        for (path, j) in list.into_iter().rev() {
            let Some(b) = j.get("minecraft:block") else { continue };
            let Some(name) = b["description"]["identifier"].as_str() else { continue };
            if name.starts_with("minecraft:") || !seen.insert(name.to_string()) {
                continue;
            }
            match super::addon_blocks::convert(name, &j, p, next_id) {
                Ok(blk) => {
                    blocks.push(blk);
                    next_id += 1;
                }
                Err(e) => eprintln!("アドオン: ブロック {name} を読めない（{}）: {e}", path.display()),
            }
        }
    }
    // ドロップ（ブロックの loot が指すファイルだけ読む）
    let mut loot = HashMap::new();
    for blk in &blocks {
        for l in blk.loot_paths() {
            if loot.contains_key(l) {
                continue;
            }
            let table = packs.iter().find_map(|p| std::fs::read(p.dir.join(l)).ok().and_then(|b| parse_json(&b)));
            loot.insert(l.to_string(), table.map(|t| super::addon_blocks::loot_outcomes(&t)).unwrap_or_default());
        }
    }
    // アイテム
    let mut ir = super::addon_items::build(&packs, vanilla, &blocks);
    let default_hash: HashMap<String, i32> =
        blocks.iter().map(|b| (b.name.clone(), crate::data::network_block_hash(&b.name, &b.all_states()[0]) as i32)).collect();
    let creative = super::addon_creative::build(&packs, &mut ir, &blocks, &|n| default_hash.get(n).copied().unwrap_or(0));
    let crafting = super::addon_creative::remap_crafting(&ir.remap);
    let recipes = super::addon_recipes::load(&packs);
    super::bp::camera::load(&packs);
    super::bp::biome::load(&packs, server_root, world);
    super::bp::feature::load(&packs);
    super::cmd_dialogue::load(&packs);
    // 独自モブ
    // 行動パックのアニメーション（モブより先に読む。種類ごとに引くため）
    super::bp::anim::load(&packs);
    let (entities, entity_order) = super::addon_entities::load(&packs);
    let unknown = super::bp::entity::unknown_list();
    if !unknown.is_empty() {
        eprintln!("アドオン: モブの部品のうち動かさないもの {} 種: {}", unknown.len(), unknown.join("・"));
    }
    let entity_index: HashMap<String, usize> = entities.iter().enumerate().map(|(i, d)| (d.id.clone(), i)).collect();
    let actor_ids = (!entities.is_empty()).then(|| super::addon_entities::actor_identifiers_body(&entities, &entity_order));
    let mut sync_props = vec![];
    for body in crate::data::bds_packets_multi(165) {
        // バニラのもの（パックで上書きされた種類は飛ばす）
        let ty = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(body), crate::proto::nbt::Enc::Network).ok().and_then(|c| c.str("type").map(String::from));
        if ty.is_some_and(|t| entity_index.contains_key(&t)) {
            continue;
        }
        sync_props.push(crate::proto::packets::packet(165, |w| {
            w.bytes(body);
        }));
    }
    for d in &entities {
        if let Some(body) = super::addon_entities::sync_property_body(&d.id, &d.props) {
            sync_props.push(crate::proto::packets::packet(165, |w| {
                w.bytes(&body);
            }));
        }
    }
    let entity_loot = super::addon_entities::loot_json(&packs, &entities);
    // 湧き方（spawn_rules/。同じ identifier は上のパックが勝つ）
    let mut spawn_rules: Vec<J> = vec![];
    let mut spawn_ids = std::collections::HashSet::new();
    for p in &packs {
        for (_, j) in walk_json(&p.dir, "spawn_rules") {
            let Some(id) = j.get("minecraft:spawn_rules").and_then(|s| s.get("description")).and_then(|d| d.get("identifier")).and_then(|x| x.as_str()) else { continue };
            if spawn_ids.insert(id.to_string()) {
                spawn_rules.push(j);
            }
        }
    }
    let load_ms = t.elapsed().as_millis();
    eprintln!(
        "アドオン: 独自ブロック {}・アイテム {}（独自 {}・番号が変わったバニラ {}）・ドロップの表 {}・モブ {}（property を送る種類 {}・モブのドロップ表 {}）・{} ms",
        blocks.len(),
        ir.items.len(),
        ir.props.len(),
        ir.remap.len(),
        loot.len(),
        entities.len(),
        sync_props.len(),
        entity_loot.len(),
        load_ms
    );
    let entries = blocks.iter_mut().map(|b| (b.name.clone(), std::mem::take(&mut b.nbt))).collect();
    Some(Addons {
        packs,
        work: std::sync::Mutex::new(Some(Work { blocks, item_props: ir.props, loot, recipes })),
        items: std::sync::Mutex::new(ir.items),
        entries: std::sync::Mutex::new(entries),
        remap: ir.remap,
        creative,
        crafting: std::sync::Mutex::new(None),
        crafting_base: std::sync::Mutex::new(crafting),
        load_ms,
        entities,
        entity_index,
        actor_ids,
        sync_props,
        entity_loot: std::sync::Mutex::new(Some(entity_loot)),
        spawn_rules: std::sync::Mutex::new(Some(spawn_rules)),
        block_custom: Default::default(),
    })
}

impl Addons {
    pub fn take_items(&self) -> Vec<ItemEntry> {
        std::mem::take(&mut *self.items.lock().unwrap())
    }

    /// 呼んだスレッドの領域へ写して返す（読み込み用の領域を残さないため）
    pub fn take_block_entries(&self) -> Vec<(String, Compound)> {
        let v = std::mem::take(&mut *self.entries.lock().unwrap());
        let out = v.clone();
        drop(v);
        // 読み込みで使った領域を OS へ返す（glibc は返さずに持ち続ける）
        crate::os::malloc_trim();
        out
    }

    /// 独自ブロックの全部の状態を表に足す（KWF の mc: のパレットがこれで引ける）
    pub fn add_states(&self, blocks: &mut crate::data::Blocks) {
        let before = blocks.states.len();
        let g = self.work.lock().unwrap();
        for b in g.iter().flat_map(|w| w.blocks.iter()) {
            for st in b.all_states() {
                blocks.add(&b.name, st);
            }
        }
        eprintln!("アドオン: ブロックの状態 {} を足した", blocks.states.len() - before);
    }

    /// サーバーで使う表（壊す時間・明るさ・当たり判定・ドロップ・アイテムの性質・置くブロック）に入れる
    pub fn apply(&self, t: &mut super::items::Tables, blocks: &crate::data::Blocks) {
        let Some(w) = self.work.lock().unwrap().take() else { return };
        // ドロップの表の番号（loot のパス → drop_table の番号）
        let mut drop_index: HashMap<&str, usize> = HashMap::new();
        for (path, oc) in &w.loot {
            drop_index.insert(path.as_str(), t.drop_table.len());
            t.drop_table.push(oc.clone());
        }
        super::bp::block::set(w.blocks.iter().filter(|b| !b.x.is_empty() || !b.x.tags.is_empty()).map(|b| (b.name.clone(), b.x.clone())).collect());
        for b in &w.blocks {
            if b.workbench {
                t.workbenches.insert(b.name.clone());
            }
            // loot が無ければ自分自身を 1 個落とす（BDS と同じ）
            let own = t.drop_table.len();
            t.drop_table.push(vec![(vec![(b.name.clone(), 0, 1)], 1.0)]);
            for st in b.all_states() {
                let p = b.phys_for(&st);
                let drop = match p.loot.as_deref() {
                    Some(l) => drop_index.get(l).copied(),
                    None => Some(own),
                };
                let h = crate::data::network_block_hash(&b.name, &st);
                let mut p = b.props(&st, drop);
                // シルクタッチで掘ると loot に関係なくブロックそのものを落とす（12/14 BDS 1.26.70.3 で測った: loot なし・空の loot・
                // 土を落とす loot のどれも、シルクタッチのツルハシでは自分自身を 1 個。KaroEarth の鉱石は空の loot＋スクリプトの落とし物で、
                // スクリプトはシルクタッチのとき何も出さないので、KDS では何も落ちなかった）
                p.drops[1] = Some(own);
                // タグ minecraft:is_<道具>_item_destructible: その道具が効く（道具の段の速さ・効率。クライアントもその速さで掘る）。
                // 12/13 Earth: 効かないことにしていたので、ツルハシで掘るとクライアントが 2〜12 倍早く壊し終わり、「速すぎる破壊」で断って壊せなかった
                p.effective = tool_kinds(&b.x.tags);
                t.blocks.insert(h, p);
                let c = b.custom_for(&st);
                if !c.0.is_empty() {
                    self.block_custom.lock().unwrap().insert(h, c);
                }
            }
            if let Some(d) = blocks.find(&b.name, &b.all_states()[0]) {
                if let Some(info) = t.by_name(&b.name) {
                    let id = info.id;
                    t.add_item_block(id, 0, d.network_hash);
                }
            }
        }
        super::bp::item::set(w.item_props.iter().filter(|(_, p)| !p.x.is_empty()).map(|(n, p)| (n.clone(), p.x.clone())).collect());
        for (name, p) in &w.item_props {
            if let Some(blk) = &p.block {
                if let (Some(info), Some(d)) = (t.by_name(name), blocks.default_of(blk)) {
                    let id = info.id;
                    t.add_item_block(id, 0, d.network_hash);
                    // 別の名前のブロックを置くだけの物（作物の種・実など）は、保存・送る形に Block を付けない（#1598。items.rs）
                    if crate::game::bp::block::full(blk) != *name {
                        super::items::add_placer_only(name);
                    }
                }
            }
            // 新しい形式でバニラを定義し直した物（古い形式は props に入らない）
            if name.starts_with("minecraft:") {
                if let Some(id) = t.by_name(name).map(|i| i.id) {
                    t.replaced.insert(id);
                }
            }
            if let (Some(f), Some(id)) = (&p.food, t.by_name(name).map(|i| i.id)) {
                t.addon_foods.insert(id, (f.0, f.1, f.2, f.3.clone(), p.x.use_ticks.unwrap_or(32)));
            }
            if let Some(info) = t.by_name_mut(name) {
                info.max_count = p.max_count.max(1);
                info.durability = p.durability;
                info.attack = p.damage;
                if p.armour.is_some() {
                    info.armour = p.armour.clone();
                    info.defence = p.protection as f32;
                }
            }
        }
        // レシピ（バニラの番号より後ろの番号を使う）
        let first = t.recipes.keys().max().copied().unwrap_or(0) + 1;
        let add = super::addon_recipes::encode(w.recipes, t, first.max(100_000), &|n| blocks.default_of(n).is_some());
        let base = self.crafting_base.lock().unwrap().take();
        let body = base.unwrap_or_else(|| crate::data::vanilla().bds[&52].to_vec());
        match super::addon_creative::splice_recipes(&body, &add) {
            Ok(b) => {
                if let Some(p) = std::env::var_os("KARO_DUMP_CRAFTING") {
                    let _ = std::fs::write(p, &b);
                }
                *self.crafting.lock().unwrap() = Some(std::sync::Arc::new(b))
            }
            Err(e) => {
                eprintln!("アドオン: CraftingData にレシピを足せない（足さずに送る）: {e}");
                *self.crafting.lock().unwrap() = Some(std::sync::Arc::new(body));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手分けして読んでも、返す順番は readdir の順のまま（ブロック・アイテムの番号がこの順で決まる）。読めない物は飛ばす
    #[test]
    fn walk_json_keeps_the_order() {
        let root = std::env::temp_dir().join(format!("karo-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for i in 0..1700 {
            let d = root.join(format!("blocks/{}", i % 7));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("{i}.json")), if i == 900 { "{".into() } else { format!("{{\"n\": {i}}} // {i}") }).unwrap();
            std::fs::write(d.join(format!("{i}.txt")), "x").unwrap();
        }
        let mut want = vec![];
        for d in std::fs::read_dir(root.join("blocks")).unwrap().flatten() {
            want.extend(std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().unwrap() == "json" && !p.ends_with("900.json")));
        }
        let got = walk_json(&root, "blocks");
        assert_eq!(got.len(), 1699);
        assert_eq!(got.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(), want);
        assert!(got.iter().all(|(p, j)| p.file_stem().unwrap().to_str() == Some(j["n"].to_string().as_str())));
        assert!(walk_json(&root, "nothing").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn json_comments() {
        let j = parse_json(b"{\n// c\n\"a\": \"x//y\", /* b */ \"b\": [1,2,],\n}").unwrap();
        assert_eq!(j["a"], "x//y");
        assert_eq!(j["b"].as_array().unwrap().len(), 2);
        assert_eq!(molang_version(version_num(&J::String("1.26.60".into()))), 13);
        assert_eq!(molang_version(version_num(&J::String("1.19.40".into()))), 6);
    }

    fn rss() -> u64 {
        crate::os::proc_status_kb("VmRSS")
    }

    fn trim() {
        crate::os::malloc_trim();
    }

    /// KARO_ADDON_SHARED=<ワールド> のときだけ、Shared を作ってから中身を 1 つずつ捨て、どこがメモリを持つか出す
    #[test]
    fn memory_shared() {
        let Ok(w) = std::env::var("KARO_ADDON_SHARED") else { return };
        let _ = crate::data::vanilla();
        trim();
        let r0 = rss();
        if std::env::var("KARO_ADDON_OFF").is_err() {
            init(Path::new("/nonexistent"), Some(Path::new(&w)));
        }
        let cfg = crate::config::Config::load(Path::new(&std::env::var("KARO_ADDON_ROOT").unwrap_or_default())).unwrap();
        let mut sh = super::super::session::Shared::new(None, cfg);
        trim();
        println!("MEM Shared 作成 +{}kB", rss() as i64 - r0 as i64);
        let mut step = |what: &str, f: &mut dyn FnMut()| {
            let b = rss();
            f();
            trim();
            println!("MEM {what}: {}kB", b as i64 - rss() as i64);
        };
        step("block_entries", &mut || drop(std::mem::take(&mut sh.block_entries)));
        step("item_registry", &mut || drop(std::mem::take(&mut sh.item_registry)));
        step("tables.items/creative", &mut || {
            sh.tables.items = vec![];
            sh.tables.creative = Default::default();
        });
        step("tables.blocks", &mut || sh.tables.blocks = Default::default());
        step("tables.drop/recipes", &mut || {
            sh.tables.drop_table = vec![];
            sh.tables.recipes = Default::default();
        });
        step("blocks", &mut || sh.blocks.states = vec![]);
        drop(sh);
        trim();
        println!("MEM 全部 +{}kB", rss() as i64 - r0 as i64);
    }

    /// KARO_ADDON_CHUNKS=<KWF のワールド> のとき: 全チャンクをネットワークの形にして、パレットに独自ブロックの
    /// ハッシュがそのまま入っているか（石に置き換わっていないか）を数える
    #[test]
    fn chunks_have_addon_blocks() {
        let Ok(w) = std::env::var("KARO_ADDON_CHUNKS") else { return };
        let root = Path::new(&w);
        init(Path::new("/nonexistent"), Some(root));
        let cfg = crate::config::Config::load(Path::new(&std::env::var("KARO_ADDON_ROOT").unwrap_or_default())).unwrap();
        let mut sh = super::super::session::Shared::new(None, cfg);
        sh.use_world(root).unwrap();
        let custom: std::collections::HashSet<u32> = sh.blocks.states.iter().filter(|s| !s.name.starts_with("minecraft:")).map(|s| s.network_hash).collect();
        let world = sh.world().unwrap();
        let (mut chunks, mut custom_entries, mut stone_entries) = (0, 0u64, 0u64);
        let mut names: HashMap<u32, u64> = HashMap::new();
        for (d, rx, rz) in crate::world::kwf::list_regions(root).unwrap() {
            if d != 0 {
                continue;
            }
            for cx in rx * 32..rx * 32 + 32 {
                for cz in rz * 32..rz * 32 + 32 {
                    let pos = crate::world::bedrock::ChunkPos { x: cx, z: cz, dim: 0 };
                    let Ok(Some(c)) = world.network_chunk(pos, &sh.blocks, sh.air, sh.fallback_block) else { continue };
                    chunks += 1;
                    // サブチャンク v9: 版・層の数・y、層ごとに 頭(bits<<1|1)・words・varint 数・varint ハッシュ
                    let mut r = crate::proto::io::Reader::new(&c.payload);
                    for _ in 0..c.sub_count {
                        let (Ok(_v), Ok(layers), Ok(_y)) = (r.u8(), r.u8(), r.u8()) else { break };
                        for _ in 0..layers {
                            let h = r.u8().unwrap();
                            let bits = (h >> 1) as usize;
                            let n = if bits == 0 {
                                1
                            } else {
                                let per = 32 / bits;
                                r.take(4096_usize.div_ceil(per) * 4).unwrap();
                                r.vari32().unwrap() as usize
                            };
                            for _ in 0..n {
                                let x = r.vari32().unwrap() as u32;
                                if custom.contains(&x) {
                                    custom_entries += 1;
                                    *names.entry(x).or_default() += 1;
                                }
                                if x == sh.fallback_block {
                                    stone_entries += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        let unknown = world.unknown_states.lock().unwrap().clone();
        println!(
            "CHUNK チャンク {chunks}・パレットの独自ブロック {custom_entries} 件（{} 状態）・石 {stone_entries} 件・石に置き換えた名前 {:?}",
            names.len(),
            unknown
        );
        assert!(custom_entries > 0);
    }

    /// KARO_ADDON_WORLD=<world_behavior_packs.json のあるフォルダ> KARO_BP_DIRS=... のときだけ、メモリの内訳を出す
    #[test]
    fn memory_breakdown() {
        let Ok(w) = std::env::var("KARO_ADDON_WORLD") else { return };
        let _ = crate::data::vanilla();
        trim();
        let r0 = rss();
        let a = load(Path::new("/nonexistent"), Path::new(&w)).expect("行動パック");
        trim();
        let r1 = rss();
        let items = a.take_items();
        let reg = crate::proto::packets::item_registry(&items);
        drop(items);
        trim();
        let r2 = rss();
        drop(a.take_block_entries());
        trim();
        let r3 = rss();
        let mut a = a;
        let mut step = |what: &str, f: &mut dyn FnMut()| {
            let b = rss();
            f();
            trim();
            println!("MEM {what}: {}kB", b as i64 - rss() as i64);
        };
        step("work（ブロック・アイテムの性質・ドロップ）", &mut || drop(a.work.lock().unwrap().take()));
        step("crafting", &mut || drop(a.crafting.lock().unwrap().take()));
        drop(a);
        trim();
        let r4 = rss();
        println!(
            "MEM 読む前 {r0}kB・読んだ後 {r1}kB・アイテム表をバイト列にした後 {r2}kB（{}kB）・BlockProperties を捨てた後 {r3}kB・全部捨てた後 {r4}kB",
            reg.len() / 1024
        );
    }
}

/// 独自ブロックのタグから、速く掘れる道具の種類（pickaxe・axe・shovel・hoe・sword）
fn tool_kinds(tags: &[String]) -> Vec<String> {
    tags.iter().filter_map(|t| t.strip_prefix("minecraft:is_").and_then(|r| r.strip_suffix("_item_destructible"))).map(String::from).collect()
}

#[cfg(test)]
mod tool_kind_tests {
    #[test]
    fn tags_to_tools() {
        let t = |v: &[&str]| super::tool_kinds(&v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!(t(&["minecraft:is_pickaxe_item_destructible", "furniture"]), vec!["pickaxe"]);
        assert_eq!(t(&["minecraft:is_shovel_item_destructible", "minecraft:is_axe_item_destructible"]), vec!["shovel", "axe"]);
        assert!(t(&["stone"]).is_empty());
    }
}
