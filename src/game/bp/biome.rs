//! 行動パックの独自バイオーム（biomes/*.json の minecraft:biome）。12/8 に BDS 1.26.66 で Earth の 8 つを写して合わせた
//! （写し: /srv/bulk/work/biomecap/。world は wt-addon-bds/worlds/biomecap2）。
//!
//! BDS がすること（確かめたこと）:
//! - 番号: 30000 から 1 つずつ。ワールドの LevelDB の BiomeIdsTable（{list: [{id: short, name}]}）に残し、次からはそれを使う。
//!   新しく足す順は readdir の順でも名前の順でもなかった（ハッシュの順らしい）。karo は表に無いものを readdir の順で足す。
//! - BiomeDefinitionList: バニラの後ろに足す。番号あり・depth 0.1・scale 0.2・水の色 0xA660B7FF（資源パックの water_appearance は使わない）・
//!   rain は downfall > 0・foliage_snow は気温 < 0.15 のとき min(1, downfall × 1.15957)（バニラの値から）。タグは書いた順
//!   （BDS は最初の 2 つが入れ替わっていた。クライアントは順を見ないので合わせていない）。名前とタグの文字列は表の後ろに足す。
//! - 生成: minecraft:replace_biomes で、targets のバイオームの一部（amount・noise_frequency_scale）を置き換える。
//!   /locate biome mc:… も見つける（seed 1 で ochre_badlands は「近くに無い」）。karo の地形生成（src/worldgen）にはまだ入れていない。
//! - スクリプト: BiomeTypes.getAll() に mc:… が入り、getTags() は上のタグ。
//!
//! karo の番号は <ワールド>/karo-biome-ids.txt（1 行「番号 名前」）に残す。無ければ globals.kwg の BiomeIdsTable から作る。
//! karo-world export はこれを BiomeIdsTable として書き戻す（world/bds_export.rs）。
//! Java 版へ色を出すとき（src/java）は all() の client（資源パックの client_biome の空・水・霧の色）を使う。

use super::super::addon::{walk_json, Pack};
use serde_json::Value as J;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

pub const FIRST_ID: u16 = 30000;
pub const IDS_FILE: &str = "karo-biome-ids.txt";

/// replace_biomes の 1 つ
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Replace {
    pub dimension: String,
    pub targets: Vec<String>,
    pub amount: f32,
    pub noise_frequency_scale: f32,
}

/// surface_builder（overworld 型）の材料
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface {
    pub kind: String,
    pub top: String,
    pub mid: String,
    pub sea_floor: String,
    pub foundation: String,
    pub sea: String,
    pub sea_floor_depth: i32,
}

/// 資源パックの client_biome の色（0xRRGGBB）
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Client {
    pub sky: Option<u32>,
    pub water: Option<u32>,
    /// fog_appearance の霧（fogs/*.json の distance.air.fog_color）
    pub fog: Option<u32>,
    pub water_fog: Option<u32>,
    pub grass: Option<u32>,
    pub foliage: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Def {
    /// mc:salt_flats のような名前
    pub name: String,
    pub id: u16,
    pub temperature: f32,
    pub downfall: f32,
    pub tags: Vec<String>,
    pub replace: Vec<Replace>,
    pub surface: Option<Surface>,
    pub client: Client,
}

impl Def {
    pub fn rain(&self) -> bool {
        self.downfall > 0.0
    }
    /// BDS の BiomeDefinitionList の foliage_snow（バニラの値: 気温 < 0.15 で downfall × 1.15957、1 まで）
    pub fn foliage_snow(&self) -> f32 {
        if self.temperature < 0.15 {
            (self.downfall * 1.159_572_2).min(1.0)
        } else {
            0.0
        }
    }
}

static DEFS: OnceLock<Vec<Def>> = OnceLock::new();

/// 独自バイオーム（番号の順）。読み込む前・無ければ空
pub fn all() -> &'static [Def] {
    DEFS.get().map(|v| v.as_slice()).unwrap_or(&[])
}

pub fn by_id(id: u32) -> Option<&'static Def> {
    all().iter().find(|d| d.id as u32 == id)
}

pub fn by_name(n: &str) -> Option<&'static Def> {
    all().iter().find(|d| d.name == n)
}

fn color(v: &J) -> Option<u32> {
    match v {
        J::String(s) => u32::from_str_radix(s.trim_start_matches('#').get(..6)?, 16).ok(),
        J::Array(a) if a.len() >= 3 => {
            let c = |i: usize| a[i].as_f64().map(|x| if x <= 1.0 { (x * 255.0).round() as u32 } else { x as u32 });
            Some((c(0)? << 16) | (c(1)? << 8) | c(2)?)
        }
        _ => None,
    }
}

fn s(v: &J) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// 1 つの biomes/*.json → Def（番号はまだ 0）
pub fn parse(j: &J) -> Option<Def> {
    let b = j.get("minecraft:biome")?;
    let name = b["description"]["identifier"].as_str()?.to_string();
    let c = &b["components"];
    let cl = &c["minecraft:climate"];
    let replace = c["minecraft:replace_biomes"]["replacements"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Replace {
            dimension: s(&r["dimension"]),
            targets: r["targets"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
            amount: r["amount"].as_f64().unwrap_or(0.0) as f32,
            noise_frequency_scale: r["noise_frequency_scale"].as_f64().unwrap_or(1.0) as f32,
        })
        .collect();
    let sb = &c["minecraft:surface_builder"]["builder"];
    let surface = sb.is_object().then(|| Surface {
        kind: s(&sb["type"]),
        top: s(&sb["top_material"]),
        mid: s(&sb["mid_material"]),
        sea_floor: s(&sb["sea_floor_material"]),
        foundation: s(&sb["foundation_material"]),
        sea: s(&sb["sea_material"]),
        sea_floor_depth: sb["sea_floor_depth"].as_i64().unwrap_or(7) as i32,
    });
    Some(Def {
        name,
        id: 0,
        temperature: cl["temperature"].as_f64().unwrap_or(0.5) as f32,
        downfall: cl["downfall"].as_f64().unwrap_or(0.5) as f32,
        tags: c["minecraft:tags"]["tags"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
        replace,
        surface,
        client: Client::default(),
    })
}

/// 番号の表（名前 → 番号）。<ワールド>/karo-biome-ids.txt、無ければ globals.kwg の BiomeIdsTable
fn read_ids(world: &Path) -> HashMap<String, u16> {
    let mut m = HashMap::new();
    if let Ok(t) = std::fs::read_to_string(world.join(IDS_FILE)) {
        for l in t.lines() {
            let mut it = l.split_whitespace();
            if let (Some(i), Some(n)) = (it.next().and_then(|x| x.parse().ok()), it.next()) {
                m.insert(n.to_string(), i);
            }
        }
        return m;
    }
    let Ok(mut g) = crate::world::kwf::GlobalsReader::open(world) else { return m };
    while let Ok(Some((k, v))) = g.next_entry() {
        if k == b"BiomeIdsTable" {
            m = parse_table(&v);
            break;
        }
    }
    m
}

/// LevelDB の BiomeIdsTable（LittleEndian の NBT）→ 名前 → 番号
pub fn parse_table(v: &[u8]) -> HashMap<String, u16> {
    use crate::proto::nbt::Value;
    let mut m = HashMap::new();
    let Ok(c) = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(v), crate::proto::nbt::Enc::LittleEndian) else { return m };
    if let Some(Value::List(_, l)) = c.get("list") {
        for e in l {
            if let Value::Compound(e) = e {
                if let (Some(Value::Short(i)), Some(n)) = (e.get("id"), e.str("name")) {
                    m.insert(n.to_string(), *i as u16);
                }
            }
        }
    }
    m
}

/// 名前 → 番号 から BiomeIdsTable（LittleEndian の NBT）。karo-world export が書く
pub fn table_bytes(ids: &[(u16, String)]) -> Vec<u8> {
    use crate::proto::nbt::{Compound, Value};
    let list = ids.iter().map(|(i, n)| Value::Compound(Compound::new().with("id", Value::Short(*i as i16)).with("name", Value::String(n.clone())))).collect();
    crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::LittleEndian, &Compound::new().with("list", Value::List(10, list)))
}

/// <ワールド>/karo-biome-ids.txt（無ければ None）
pub fn saved_table(world: &Path) -> Option<Vec<(u16, String)>> {
    let t = std::fs::read_to_string(world.join(IDS_FILE)).ok()?;
    let v: Vec<(u16, String)> = t
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.to_string()))
        })
        .collect();
    (!v.is_empty()).then_some(v)
}

/// 資源パックの client_biome（サーバーの resource_packs・development_resource_packs・KARO_PACK_DIRS の、フォルダのもの）
fn client_colors(server_root: &Path) -> HashMap<String, Client> {
    let mut dirs = vec![server_root.join("resource_packs"), server_root.join("development_resource_packs")];
    if let Ok(extra) = std::env::var("KARO_PACK_DIRS") {
        dirs.extend(extra.split(':').filter(|s| !s.is_empty()).map(std::path::PathBuf::from));
    }
    let mut out: HashMap<String, Client> = HashMap::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.join("biomes").is_dir() {
                continue;
            }
            let mut fogs: HashMap<String, (Option<u32>, Option<u32>)> = HashMap::new();
            for (_, j) in walk_json(&p, "fogs") {
                let f = &j["minecraft:fog_settings"];
                if let Some(id) = f["description"]["identifier"].as_str() {
                    fogs.insert(id.to_string(), (color(&f["distance"]["air"]["fog_color"]), color(&f["distance"]["water"]["fog_color"])));
                }
            }
            for (_, j) in walk_json(&p, "biomes") {
                let b = &j["minecraft:client_biome"];
                let Some(id) = b["description"]["identifier"].as_str() else { continue };
                let c = &b["components"];
                let fog = c["minecraft:fog_appearance"]["fog_identifier"].as_str().and_then(|f| fogs.get(f)).copied().unwrap_or_default();
                out.entry(id.to_string()).or_insert(Client {
                    sky: color(&c["minecraft:sky_color"]["sky_color"]),
                    water: color(&c["minecraft:water_appearance"]["surface_color"]),
                    fog: fog.0,
                    water_fog: fog.1,
                    grass: color(&c["minecraft:grass_appearance"]["color"]),
                    foliage: color(&c["minecraft:foliage_appearance"]["color"]),
                });
            }
        }
    }
    out
}

/// 起動時に 1 度（addon::load）。上のパックが勝つ
pub fn load(packs: &[Pack], server_root: &Path, world: &Path) {
    let mut defs: Vec<Def> = vec![];
    for p in packs {
        for (_, j) in walk_json(&p.dir, "biomes") {
            if let Some(d) = parse(&j) {
                if d.name.starts_with("minecraft:") || defs.iter().any(|x| x.name == d.name) {
                    continue;
                }
                defs.push(d);
            }
        }
    }
    if defs.is_empty() {
        let _ = DEFS.set(vec![]);
        return;
    }
    let mut ids = read_ids(world);
    let had = ids.len();
    let mut next = ids.values().copied().max().map(|x| x + 1).unwrap_or(FIRST_ID).max(FIRST_ID);
    for d in &mut defs {
        d.id = *ids.entry(d.name.clone()).or_insert_with(|| {
            next += 1;
            next - 1
        });
    }
    if ids.len() != had || !world.join(IDS_FILE).exists() {
        let mut v: Vec<(&String, &u16)> = ids.iter().collect();
        v.sort_by_key(|x| *x.1);
        let text: String = v.iter().map(|(n, i)| format!("{i} {n}\n")).collect();
        if let Err(e) = crate::config::write_atomic(&world.join(IDS_FILE), text.as_bytes()) {
            eprintln!("アドオン: {IDS_FILE} を書けない: {e}");
        }
    }
    let cl = client_colors(server_root);
    for d in &mut defs {
        if let Some(c) = cl.get(&d.name) {
            d.client = c.clone();
        }
    }
    defs.sort_by_key(|d| d.id);
    eprintln!("アドオン: 独自バイオーム {} 個（{}）", defs.len(), defs.iter().map(|d| format!("{} {}", d.id, d.name)).collect::<Vec<_>>().join("・"));
    let _ = DEFS.set(defs);
}

/// BiomeDefinitionList の中身（バニラの BDS の写しに独自のものを足す）。独自が無ければ None
pub fn definition_list_body() -> Option<Vec<u8>> {
    static B: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    B.get_or_init(|| {
        if all().is_empty() {
            return None;
        }
        let base = crate::data::vanilla().bds.get(&crate::proto::packets::id::BIOME_DEFINITION_LIST)?;
        match append(base, all()) {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("アドオン: BiomeDefinitionList に独自バイオームを足せない: {e}");
                None
            }
        }
    })
    .clone()
}

/// 入室時の BiomeDefinitionList（独自バイオームがあれば足したもの）
pub fn packet() -> Vec<u8> {
    match definition_list_body() {
        Some(b) => crate::proto::packets::packet(crate::proto::packets::id::BIOME_DEFINITION_LIST, |w| {
            w.bytes(&b);
        }),
        None => crate::data::bds_packet(crate::proto::packets::id::BIOME_DEFINITION_LIST),
    }
}

/// 中身を読み、独自の定義と文字列を後ろに足す（1.26.66 の形。chunk generation のある定義は読めない）
pub fn append(base: &[u8], defs: &[Def]) -> crate::proto::io::Result<Vec<u8>> {
    use crate::proto::io::{DecodeError, Reader, Writer};
    let mut r = Reader::new(base);
    let n = r.varu32()?;
    let start = base.len() - r.remaining();
    for _ in 0..n {
        r.take(2 + 2 + 4 * 6 + 1)?;
        if r.bool()? {
            let k = r.varu32()?;
            r.take(2 * k as usize)?;
        }
        if r.bool()? {
            return Err(DecodeError("chunk generation のある定義は読めない".into()));
        }
    }
    let entries = &base[start..base.len() - r.remaining()];
    let sn = r.varu32()?;
    let mut strings: Vec<String> = (0..sn).map(|_| r.string()).collect::<Result<_, _>>()?;
    let idx = |s: &str, strings: &mut Vec<String>| -> u16 {
        match strings.iter().position(|x| x == s) {
            Some(i) => i as u16,
            None => {
                strings.push(s.to_string());
                (strings.len() - 1) as u16
            }
        }
    };
    let mut w = Writer::new();
    w.varu32(n + defs.len() as u32);
    w.bytes(entries);
    for d in defs {
        let name = idx(&d.name, &mut strings);
        let tags: Vec<u16> = d.tags.iter().map(|t| idx(t, &mut strings)).collect();
        w.u16(name).u16(d.id).f32(d.temperature).f32(d.downfall).f32(d.foliage_snow()).f32(0.1).f32(0.2).i32(0xA660_B7FFu32 as i32).bool(d.rain());
        w.bool(true).varu32(tags.len() as u32);
        for t in tags {
            w.u16(t);
        }
        w.bool(false);
    }
    w.varu32(strings.len() as u32);
    for s in &strings {
        w.string(s);
    }
    Ok(w.into_inner())
}

/// スクリプトの BiomeTypes（biomes.json の形: 名前 → [番号, タグ]。バニラは minecraft: なし、独自は名前のまま）
pub fn script_json() -> &'static str {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| {
        let raw = include_str!("../../../data/vanilla/1.26.66/biomes.json");
        if all().is_empty() {
            return raw.to_string();
        }
        let mut v: serde_json::Map<String, J> = serde_json::from_str(raw).unwrap_or_default();
        for d in all() {
            v.insert(d.name.clone(), serde_json::json!([d.id, d.tags]));
        }
        J::Object(v).to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 12/8 に BDS 1.26.66 で写した BiomeDefinitionList（Earth の 8 つ）と同じ定義になる
    #[test]
    fn like_bds() {
        let j: J = serde_json::from_str(
            r##"{"format_version":"1.26.30","minecraft:biome":{"description":{"identifier":"mc:frosted_heath"},"components":{
            "minecraft:climate":{"temperature":-0.5,"downfall":0.5,"snow_accumulation":[0,0]},
            "minecraft:replace_biomes":{"replacements":[{"dimension":"minecraft:overworld","targets":["minecraft:taiga"],"amount":0.2,"noise_frequency_scale":16}]},
            "minecraft:tags":{"tags":["overworld","monster","mc:frosted_heath","cold","animal"]}}}}"##,
        )
        .unwrap();
        let mut d = parse(&j).unwrap();
        d.id = 30006;
        assert_eq!(d.replace[0].targets, vec!["minecraft:taiga"]);
        let base = crate::data::vanilla().bds.get(&crate::proto::packets::id::BIOME_DEFINITION_LIST).unwrap();
        let out = append(base, std::slice::from_ref(&d)).unwrap();
        assert_eq!(out[0], base[0] + 1);
        // BDS: c3003675000000bf0000003fdd6c143fcdcccc3dcdcc4c3effb760a601（名前の番号のあと）
        let want = hex("3675000000bf0000003fdd6c143fcdcccc3dcdcc4c3effb760a601");
        assert!(out.windows(want.len()).any(|w| w == want.as_slice()), "frosted_heath の定義が BDS と同じ");
        assert_eq!(parse_table(&table_bytes(&[(30000, "mc:a".into())])).get("mc:a"), Some(&30000));
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
}
