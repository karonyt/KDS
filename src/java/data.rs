//! Java 版の表（data/java/<版>、tools/java-data.py が公式の server.jar・GeyserMC/mappings・minecraft-data から作ったもの）。
//! KARO_JAVA_PORT を設定したときだけ読む（設定しなければメモリも時間も使わない）。

use super::codec::{Nbt, W};
use crate::data::Blocks;
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;

macro_rules! jfile {
    ($f:literal) => {
        include_bytes!(concat!("../../data/java/26.3/", $f))
    };
}

pub struct BlockInfo {
    pub name: String,
    pub min: u32,
    pub max: u32,
    pub default: u32,
    pub light: u8,
    pub filter: u8,
}

pub struct EntityInfo {
    pub name: String,
    pub bedrock: String,
    pub width: f32,
    pub height: f32,
    /// メタデータの並び（番号 = 位置）
    pub meta: Vec<String>,
}

impl EntityInfo {
    pub fn meta_index(&self, key: &str) -> Option<u8> {
        self.meta.iter().position(|m| m == key).map(|i| i as u8)
    }
}

pub struct ItemInfo {
    pub name: String,
    pub bedrock: String,
    pub data: u32,
    pub max: u8,
}

pub struct JavaData {
    pub version: String,
    pub protocol: i32,
    /// Java の状態 → 統合版のネットワークのハッシュ（無ければ石）
    pub to_bedrock: Vec<u32>,
    /// 統合版のハッシュ → Java の状態（同じものが複数あれば、Java の既定にいちばん近いもの）
    pub from_bedrock: HashMap<u32, u32>,
    /// Java の状態 → 水を含む版（waterlogged=true。無ければ自分）
    pub waterlogged: Vec<u32>,
    /// Java の状態 → ブロックの番号
    pub state_block: Vec<u16>,
    /// 状態ごと: 光る強さ・光を遮る量（0〜15）・液体を含むか
    pub emit: Vec<u8>,
    pub filter: Vec<u8>,
    pub fluid: Vec<bool>,
    pub blocks: Vec<BlockInfo>,
    pub stone: u32,
    pub air: u32,
    pub items: Vec<ItemInfo>,
    /// 統合版の (名前, data) → Java のアイテム
    /// 統合版の名前 → (data, Java の番号) の並び（引くときに文字列を作らない）
    item_from: HashMap<String, Vec<(u32, u32)>>,
    item_from_name: HashMap<String, u32>,
    pub entities: Vec<EntityInfo>,
    entity_from: HashMap<String, u32>,
    /// 統合版のバイオームの番号 → Java（送る順の番号）
    pub biome_from: HashMap<u32, u32>,
    pub biome_count: u32,
    pub plains: u32,
    /// 同期するレジストリ（送る順）と中身
    pub registries: Vec<(String, Vec<String>)>,
    /// レジストリ → (タグ, 番号)
    pub tags: Vec<(String, Vec<(String, Vec<u32>)>)>,
    /// 段階 → 向き → 名前 → 番号（引くときに文字列を作らない）
    packets: HashMap<String, HashMap<String, HashMap<String, i32>>>,
    /// 統合版で見つからなかった状態の数（ログ用）
    pub missing: usize,
}

fn tsv(b: &[u8]) -> impl Iterator<Item = Vec<&str>> {
    std::str::from_utf8(b).unwrap_or("").lines().filter(|l| !l.is_empty()).map(|l| l.split('\t').collect())
}

fn bedrock_states(s: &str) -> Compound {
    let mut c = Compound::new();
    for kv in s.split(',').filter(|x| !x.is_empty()) {
        let Some((k, v)) = kv.split_once('=') else { continue };
        let (t, v) = v.split_at(1);
        let val = match t {
            "b" => Value::Byte(v.parse().unwrap_or(0)),
            "s" => Value::Short(v.parse().unwrap_or(0)),
            "i" => Value::Int(v.parse().unwrap_or(0)),
            _ => Value::String(v.into()),
        };
        c.insert(k.to_string(), val);
    }
    c
}

/// 表（Geyser）で当たらなかった統合版の状態を、規則で Java の状態に当てる。当てた数を返す。
/// - 水・溶岩: liquid_depth（8 以上は落ちている）→ Java の level（同じ数）
/// - 名前の違うもの（表に名前の無い統合版のブロック）: 近いものへ
/// - ほか: 同じ統合版の名前の候補のうち、性質（名前と値）の一致がいちばん多いもの（同じなら既定に近いもの）
/// Java 26.3 に無い統合版のブロック（1.26.70 の方解石・雪レンガ・氷塊レンガ・つららなど）の、見た目と形の近い代わり（統合版の名前）。
/// 状態（階段の向き・ハーフの上下・塀のつながり・柱の軸）は同じ名前なので、fill_unmatched がそのまま当てる。
fn java_stand_in(name: &str) -> Option<&'static str> {
    Some(match name.strip_prefix("minecraft:")? {
        "calcite_stairs" => "minecraft:diorite_stairs",
        "calcite_slab" => "minecraft:diorite_slab",
        "calcite_double_slab" => "minecraft:diorite_double_slab",
        "calcite_wall" | "polished_calcite_wall" | "polished_calcite_brick_wall" | "snow_brick_wall" => "minecraft:diorite_wall",
        "calcite_pillar" => "minecraft:quartz_pillar",
        "polished_calcite" => "minecraft:polished_diorite",
        "polished_calcite_stairs" => "minecraft:polished_diorite_stairs",
        "polished_calcite_slab" => "minecraft:polished_diorite_slab",
        "polished_calcite_double_slab" => "minecraft:polished_diorite_double_slab",
        "polished_calcite_bricks" => "minecraft:quartz_bricks",
        "polished_calcite_brick_stairs" | "snow_brick_stairs" => "minecraft:quartz_stairs",
        "polished_calcite_brick_slab" | "snow_brick_slab" => "minecraft:quartz_slab",
        "polished_calcite_brick_double_slab" | "snow_brick_double_slab" => "minecraft:quartz_double_slab",
        "snow_bricks" => "minecraft:snow",
        "packed_ice_bricks" | "chiseled_packed_ice" => "minecraft:packed_ice",
        "packed_ice_brick_stairs" => "minecraft:prismarine_bricks_stairs",
        "packed_ice_brick_slab" => "minecraft:prismarine_brick_slab",
        "packed_ice_brick_double_slab" => "minecraft:prismarine_brick_double_slab",
        "packed_ice_brick_wall" => "minecraft:prismarine_wall",
        "brittle_ice" => "minecraft:frosted_ice",
        "chiseled_soulshale" => "minecraft:chiseled_deepslate",
        "icicle" => "minecraft:pointed_dripstone",
        "ice_crystal" => "minecraft:amethyst_cluster",
        _ => return None,
    })
}

fn fill_unmatched(blocks: &Blocks, cands: &HashMap<String, Vec<(u32, Compound, usize)>>, from: &mut HashMap<u32, u32>, by_name_state: &dyn Fn(&str, &str) -> Option<u32>) -> usize {
    let mut added = 0;
    for b in &blocks.states {
        if from.contains_key(&b.network_hash) {
            continue;
        }
        let depth = || match b.states.get("liquid_depth") {
            Some(Value::Int(d)) => *d,
            _ => 0,
        };
        let pick = match b.name.as_str() {
            "minecraft:water" | "minecraft:flowing_water" => by_name_state("minecraft:water", &format!("level={}", depth().clamp(0, 15))),
            "minecraft:lava" | "minecraft:flowing_lava" => by_name_state("minecraft:lava", &format!("level={}", depth().clamp(0, 15))),
            // Java に無いもの: 見た目の近いもの
            "minecraft:deny" | "minecraft:allow" => by_name_state(if b.name.ends_with("deny") { "minecraft:red_concrete" } else { "minecraft:lime_concrete" }, ""),
            "minecraft:border_block" => by_name_state("minecraft:red_stained_glass", ""),
            "minecraft:frame" | "minecraft:glow_frame" => by_name_state("minecraft:air", ""),
            _ => None,
        };
        let pick = pick.or_else(|| {
            let list = cands.get(&b.name).or_else(|| cands.get(java_stand_in(&b.name)?))?;
            let mut best: Option<(u32, usize, usize)> = None;
            for (j, st, diff) in list {
                let score = b.states.0.iter().filter(|(k, v)| st.get(k) == Some(v)).count();
                if best.is_none_or(|(_, s, d)| score > s || (score == s && *diff < d)) {
                    best = Some((*j, score, *diff));
                }
            }
            best.map(|x| x.0)
        });
        if let Some(j) = pick {
            from.insert(b.network_hash, j);
            added += 1;
        }
    }
    added
}

impl JavaData {
    pub fn load(blocks: &Blocks) -> Self {
        let t0 = std::time::Instant::now();
        let mut version = String::new();
        let mut protocol = 0;
        for f in tsv(jfile!("version.txt")) {
            match f[0] {
                "name" => version = f[1].into(),
                "protocol" => protocol = f[1].parse().unwrap_or(0),
                _ => {}
            }
        }
        // ブロックの情報
        let mut binfo = vec![];
        for f in tsv(jfile!("block_info.tsv")) {
            binfo.push(BlockInfo {
                name: format!("minecraft:{}", f[1]),
                min: f[2].parse().unwrap(),
                max: f[3].parse().unwrap(),
                default: f[4].parse().unwrap(),
                light: f[5].parse().unwrap_or(0),
                filter: f[6].parse().unwrap_or(15),
            });
        }
        // 状態ごと
        let raw = {
            use std::io::Read;
            let mut s = String::new();
            flate2::read::GzDecoder::new(&jfile!("blocks.tsv.gz")[..]).read_to_string(&mut s).expect("blocks.tsv.gz");
            s
        };
        let lines: Vec<Vec<&str>> = raw.lines().map(|l| l.split('\t').collect()).collect();
        let n = lines.len();
        let stone_h = blocks.default_of("minecraft:stone").map(|b| b.network_hash).unwrap_or(0);
        let mut to_bedrock = Vec::with_capacity(n);
        let mut state_block = vec![0u16; n];
        let mut emit = vec![0u8; n];
        let mut filter = vec![0u8; n];
        let mut fluid = vec![false; n];
        for (bi, b) in binfo.iter().enumerate() {
            for s in b.min..=b.max {
                state_block[s as usize] = bi as u16;
                emit[s as usize] = b.light;
                filter[s as usize] = b.filter;
            }
        }
        let mut missing = 0;
        // 統合版の名前ごとの Java の状態の候補（表で当たらなかった統合版の状態を、性質の一致の多さで当てるため）
        let mut cands: HashMap<String, Vec<(u32, Compound, usize)>> = HashMap::new();
        // 既定の状態からの違いの数（同じ統合版の状態に当たる Java の状態のうち、いちばん少ないものを選ぶ）
        let mut best: HashMap<u32, (u32, usize)> = HashMap::new();
        let mut by_props: HashMap<(u16, String), u32> = HashMap::new();
        for (i, f) in lines.iter().enumerate() {
            let (props, bname, bst) = (f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""), f.get(3).copied().unwrap_or(""));
            by_props.insert((state_block[i], props.to_string()), i as u32);
            if props.contains("waterlogged=true") || f[0] == "water" || f[0] == "lava" || f[0] == "bubble_column" || f[0] == "kelp" || f[0] == "kelp_plant" || f[0] == "seagrass" || f[0] == "tall_seagrass" {
                fluid[i] = true;
            }
            let st = bedrock_states(bst);
            // Geyser の表は名前の "minecraft:" を省いていることがある（3,824 状態。snow・trapdoor・wall_torch など）。付けてから引く
            let full;
            let bname = if bname.contains(':') {
                bname
            } else {
                full = format!("minecraft:{bname}");
                full.as_str()
            };
            // 26.70 で増えた状態（対応表には無い）: Java の同じ名前の性質から補う（locked・bottom）
            let mut st = st;
            if let Some(k) = crate::data::added_state(bname).filter(|k| st.get(k).is_none()) {
                st.insert(k, crate::proto::nbt::Value::Byte(props.split(',').any(|p| p.strip_prefix(k).is_some_and(|r| r == "=true")) as i8));
            }
            let h = match blocks.find(bname, &st) {
                Some(b) => b.network_hash,
                None => match blocks.default_of(bname) {
                    Some(b) => {
                        missing += 1;
                        b.network_hash
                    }
                    None => {
                        missing += 1;
                        stone_h
                    }
                },
            };
            to_bedrock.push(h);
            let def = &lines[binfo[state_block[i] as usize].default as usize];
            let dprops = def.get(1).copied().unwrap_or("");
            let diff = props.split(',').zip(dprops.split(',')).filter(|(a, b)| a != b).count();
            let e = best.entry(h).or_insert((i as u32, usize::MAX));
            if diff < e.1 {
                *e = (i as u32, diff);
            }
            cands.entry(bname.to_string()).or_default().push((i as u32, st, diff));
        }
        let mut from_bedrock: HashMap<u32, u32> = best.into_iter().map(|(h, (s, _))| (h, s)).collect();
        let by_name_state = |name: &str, props: &str| -> Option<u32> {
            let b = binfo.iter().position(|b| b.name == name)?;
            by_props.get(&(b as u16, props.to_string())).copied()
        };
        let added = fill_unmatched(blocks, &cands, &mut from_bedrock, &by_name_state);
        let mut waterlogged: Vec<u32> = (0..n as u32).collect();
        for (i, f) in lines.iter().enumerate() {
            let props = f.get(1).copied().unwrap_or("");
            if props.contains("waterlogged=false") {
                let wet = props.replace("waterlogged=false", "waterlogged=true");
                if let Some(&j) = by_props.get(&(state_block[i], wet)) {
                    waterlogged[i] = j;
                }
            }
        }
        // 統合版は水を 2 層目に持つので、1 層目のブロックは乾いた状態に当てる（水があれば、送る所で waterlogged を引く）。
        // 既定が「水入り」のブロック（サンゴ・シーピクル・コンジット。32 種）は、既定に近い状態を選ぶと、陸に置いた物まで水入りに見えた（12/25 まで）
        let dry: HashMap<u32, u32> = (0..n as u32).filter(|&i| waterlogged[i as usize] != i).map(|i| (waterlogged[i as usize], i)).collect();
        for s in from_bedrock.values_mut() {
            if let Some(&d) = dry.get(s) {
                *s = d;
            }
        }
        let bidx = |name: &str| binfo.iter().find(|b| b.name == name).map(|b| b.default).unwrap_or(0);
        let stone = bidx("minecraft:stone");
        let air = bidx("minecraft:air");
        // アイテム
        let mut items = vec![];
        let mut item_from = HashMap::new();
        let mut item_from_name = HashMap::new();
        for f in tsv(jfile!("items.tsv")) {
            let id: u32 = f[0].parse().unwrap();
            let it = ItemInfo { name: format!("minecraft:{}", f[1]), bedrock: f[2].to_string(), data: f[3].parse().unwrap_or(0), max: f[4].parse().unwrap_or(64) };
            // 同じ統合版の物は、名前が同じ Java の物を先に
            let same = it.name == it.bedrock;
            let v: &mut Vec<(u32, u32)> = item_from.entry(it.bedrock.clone()).or_default();
            match v.iter_mut().find(|(d, _)| *d == it.data) {
                Some(e) if same => e.1 = id,
                Some(_) => {}
                None => v.push((it.data, id)),
            }
            if same || !item_from_name.contains_key(&it.bedrock) {
                item_from_name.insert(it.bedrock.clone(), id);
            }
            items.push(it);
        }
        // 統合版のライトブロックは明るさごとに別の名前（light_block_0〜15）。表は古い名前 light_block だけなので、
        // そのままだと Java の持ち物で石になっていた（12/8 実機）。どれも Java の light に。
        if let Some(&light) = item_from_name.get("minecraft:light_block") {
            for n in 0..16 {
                let b = format!("minecraft:light_block_{n}");
                item_from.entry(b.clone()).or_insert_with(|| vec![(0, light)]);
                item_from_name.entry(b).or_insert(light);
            }
        }
        // エンティティ
        let mut entities = vec![];
        let mut entity_from = HashMap::new();
        for f in tsv(jfile!("entities.tsv")) {
            let id: u32 = f[0].parse().unwrap();
            let e = EntityInfo {
                name: format!("minecraft:{}", f[1]),
                bedrock: f[2].to_string(),
                width: f[3].parse().unwrap_or(0.6),
                height: f[4].parse().unwrap_or(1.8),
                meta: f.get(5).map(|m| m.split(',').map(String::from).collect()).unwrap_or_default(),
            };
            if e.name == e.bedrock || !entity_from.contains_key(&e.bedrock) {
                entity_from.insert(e.bedrock.clone(), id);
            }
            entities.push(e);
        }
        // バイオーム
        let mut biome_from = HashMap::new();
        let mut biome_count = 0;
        let mut plains = 0;
        for f in tsv(jfile!("biomes.tsv")) {
            let i: u32 = f[0].parse().unwrap();
            let b: i64 = f[2].parse().unwrap_or(-1);
            if b >= 0 {
                biome_from.entry(b as u32).or_insert(i);
            }
            if f[1] == "minecraft:plains" {
                plains = i;
            }
            biome_count += 1;
        }
        let registries: Vec<(String, Vec<String>)> = tsv(jfile!("registries.tsv")).map(|f| (f[0].to_string(), f.get(1).map(|e| e.split(',').filter(|x| !x.is_empty()).map(String::from).collect()).unwrap_or_default())).collect();
        let mut tags: Vec<(String, Vec<(String, Vec<u32>)>)> = vec![];
        for f in tsv(jfile!("tags.tsv")) {
            let ids: Vec<u32> = f.get(2).map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
            if tags.last().map(|t| t.0.as_str()) != Some(f[0]) {
                tags.push((f[0].to_string(), vec![]));
            }
            tags.last_mut().unwrap().1.push((f[1].to_string(), ids));
        }
        let mut packets: HashMap<String, HashMap<String, HashMap<String, i32>>> = HashMap::new();
        for f in tsv(jfile!("packets.tsv")) {
            packets.entry(f[0].to_string()).or_default().entry(f[1].to_string()).or_default().insert(f[3].to_string(), f[2].parse().unwrap());
        }
        eprintln!(
            "java: 表 {version}（protocol {protocol}）状態 {n}（統合版に無い {missing}）・表に無い統合版の状態を規則で当てた {added}・アイテム {}・エンティティ {}・バイオーム {biome_count}・{:?}",
            items.len(),
            entities.len(),
            t0.elapsed()
        );
        JavaData { version, protocol, to_bedrock, from_bedrock, waterlogged, state_block, emit, filter, fluid, blocks: binfo, stone, air, items, item_from, item_from_name, entities, entity_from, biome_from, biome_count, plains, registries, tags, packets, missing }
    }

    /// パケットの番号（段階 handshake/status/login/configuration/play・向き clientbound/serverbound・jar の名前）
    pub fn pid(&self, state: &str, dir: &str, name: &str) -> i32 {
        *self.packets.get(state).and_then(|m| m.get(dir)).and_then(|m| m.get(name)).unwrap_or_else(|| panic!("java: パケット {state} {dir} {name} が表に無い"))
    }

    /// 統合版のブロック → Java の状態（知らないもの・アドオンは石）
    pub fn state_of(&self, bedrock: u32) -> u32 {
        self.from_bedrock.get(&bedrock).copied().unwrap_or(self.stone)
    }

    pub fn item_of(&self, bedrock_name: &str, meta: u32) -> Option<u32> {
        self.item_from
            .get(bedrock_name)
            .and_then(|v| v.iter().find(|(d, _)| *d == meta).map(|e| e.1))
            .or_else(|| self.item_from_name.get(bedrock_name).copied())
            // Java 26.3 に無い 1.26.70 の物: 近い物で見せる
            .or_else(|| {
                let n = match bedrock_name {
                    "minecraft:ice_ball" => "minecraft:snowball",
                    "minecraft:music_disc_flurry" => "minecraft:music_disc_wait",
                    "minecraft:frostbite_spawn_egg" => "minecraft:stray_spawn_egg",
                    n => java_stand_in(n)?,
                };
                self.item_from_name.get(n).copied()
            })
    }

    pub fn entity_of(&self, bedrock: &str) -> Option<u32> {
        self.entity_from.get(bedrock).copied().or_else(|| {
            // Java 26.3 に無い 1.26.70 のもの: フロストバイトはゾンビ・氷の玉は雪玉として見せる
            let n = match bedrock.trim_start_matches("minecraft:") {
                "frostbite" => "minecraft:zombie",
                "ice_ball" => "minecraft:snowball",
                // 表では統合版の名前がスプラッシュポーション・ラマと同じなので、Java の名前で引く
                // （12/25 まで、残留ポーションは投げた瓶が見えず、行商人のラマはゾンビに見えた）
                "lingering_potion" | "trader_llama" => return self.entities.iter().position(|e| e.name == bedrock).map(|i| i as u32),
                _ => return None,
            };
            self.entity_from.get(n).or_else(|| self.entity_from.get(n.trim_start_matches("minecraft:"))).copied()
        })
    }

    pub fn registry_index(&self, reg: &str, entry: &str) -> Option<u32> {
        self.registries.iter().find(|r| r.0 == reg).and_then(|r| r.1.iter().position(|e| e == entry)).map(|i| i as u32)
    }

    /// configuration で送る RegistryData（中身は known pack の minecraft:core にあるので名前だけ）
    pub fn registry_packets(&self) -> Vec<Vec<u8>> {
        let id = self.pid("configuration", "clientbound", "CLIENTBOUND_REGISTRY_DATA");
        self.registries
            .iter()
            .map(|(name, entries)| {
                let mut w = W::packet(id);
                w.string(name).varint(entries.len() as i32);
                for e in entries {
                    // 独自バイオームは要素の中身も送る（biome_reg.rs）
                    let elem = match name.as_str() {
                        "minecraft:worldgen/biome" => super::biome_reg::element(e),
                        "minecraft:dimension_type" if e == "minecraft:overworld" => overworld_type(),
                        _ => None,
                    };
                    match elem {
                        Some(n) => {
                            w.string(e).bool(true);
                            n.write(&mut w.0);
                        }
                        None => {
                            w.string(e).bool(false);
                        }
                    }
                }
                w.finish()
            })
            .collect()
    }

    /// UpdateTags（レジストリごとのタグ）
    pub fn tags_packet(&self, state: &str) -> Vec<u8> {
        let mut w = W::packet(self.pid(state, "clientbound", "CLIENTBOUND_UPDATE_TAGS"));
        w.varint(self.tags.len() as i32);
        for (reg, list) in &self.tags {
            w.string(reg).varint(list.len() as i32);
            for (t, ids) in list {
                w.string(t).varint(ids.len() as i32);
                for &i in ids {
                    w.varint(i as i32);
                }
            }
        }
        w.finish()
    }
}

static DATA: std::sync::OnceLock<JavaData> = std::sync::OnceLock::new();

/// light: 統合版の状態（network hash）の光（アドオンの light_emission。addon_light.rs）
pub fn init(blocks: &Blocks, light: &dyn Fn(u32) -> u8) -> &'static JavaData {
    DATA.get_or_init(|| {
        let mut d = JavaData::load(blocks);
        // Java 用リソースパックの独自ブロック（rpack.rs）
        let mut fb = std::mem::take(&mut d.from_bedrock);
        super::rpack::apply_blocks(&mut fb, blocks, &d);
        d.from_bedrock = fb;
        super::addon_light::apply(&mut d, blocks, light);
        super::biome_reg::apply(&mut d);
        d
    })
}

pub fn get() -> &'static JavaData {
    DATA.get().expect("java: 表を読む前に使った")
}

/// 地上の高さを変えているとき（server.properties の world-min-y・world-max-y）の、minecraft:overworld の次元の定義。
/// バニラの定義（data/java/26.3/dimension_type_overworld.json = server.jar の data/minecraft/dimension_type/overworld.json）の
/// min_y・height・logical_height だけを入れ替える。バニラの高さのままなら None（クライアントの手持ちの定義を使う）。
fn overworld_type() -> Option<Nbt> {
    let (lo, hi) = crate::world::terrain_gen::overworld_range();
    if (lo, hi) == crate::world::terrain_gen::VANILLA_OVERWORLD {
        return None;
    }
    overworld_type_for(lo, hi)
}

fn overworld_type_for(lo: i32, hi: i32) -> Option<Nbt> {
    fn conv(v: &serde_json::Value) -> Nbt {
        use serde_json::Value as J;
        match v {
            J::Bool(b) => Nbt::Byte(*b as i8),
            J::Number(n) => match n.as_i64() {
                Some(i) => Nbt::Int(i as i32),
                None => Nbt::Double(n.as_f64().unwrap_or(0.0)),
            },
            J::String(s) => Nbt::Str(s.clone()),
            J::Array(a) => Nbt::List(a.iter().map(conv).collect()),
            J::Object(o) => Nbt::Compound(o.iter().map(|(k, v)| (k.clone(), conv(v))).collect()),
            J::Null => Nbt::Byte(0),
        }
    }
    let mut v: serde_json::Value = serde_json::from_slice(jfile!("dimension_type_overworld.json")).ok()?;
    let o = v.as_object_mut()?;
    o.insert("min_y".into(), lo.into());
    o.insert("height".into(), (hi - lo).into());
    // logical_height（コーラスフルーツ・ポータルの届く高さ）は height 以下でないと、クライアントが定義を受けない
    o.insert("logical_height".into(), (hi - lo).into());
    Some(conv(&v))
}

#[cfg(test)]
mod dim_type_tests {
    use super::*;
    #[test]
    fn overworld_type_heights() {
        let Some(Nbt::Compound(f)) = overworld_type_for(-128, 512) else { panic!("定義が作れない") };
        let get = |k: &str| f.iter().find(|x| x.0 == k).map(|x| &x.1);
        assert!(matches!(get("min_y"), Some(Nbt::Int(-128))));
        assert!(matches!(get("height"), Some(Nbt::Int(640))));
        assert!(matches!(get("logical_height"), Some(Nbt::Int(640))));
        assert!(matches!(get("has_skylight"), Some(Nbt::Byte(1))));
        assert!(matches!(get("attributes"), Some(Nbt::Compound(_))));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// 1 層目のブロックは乾いた状態に当てる（既定が水入りのサンゴ・コンジットも）
    #[test]
    fn first_layer_is_dry() {
        let _ = crate::data::vanilla();
        let d = JavaData::load(&Blocks::load());
        let wet: std::collections::HashSet<u32> = d.waterlogged.iter().enumerate().filter(|x| x.0 as u32 != *x.1).map(|x| *x.1).collect();
        assert!(wet.len() > 1000);
        assert!(d.from_bedrock.values().all(|s| !wet.contains(s)));
    }
}
