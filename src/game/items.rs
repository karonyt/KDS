//! アイテム・ブロックの性質と、レシピ・クリエイティブの一覧（data/vanilla/<版>/ から）。
//! - アイテムの番号: BDS の ItemRegistry
//! - 重ねられる数・耐久・道具・防具: dragonfly.json（tools/df-export）
//! - ブロックの硬さ・ドロップ・光・燃えやすさ: dragonfly.json
//! - レシピ: recipes.json（BDS の CraftingData を tools/capture-bds decode で）
//! - クリエイティブ: BDS の CreativeContent

use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Compound, Enc, Value};
use std::collections::HashMap;

/// 1 つのアイテム（数・状態・NBT・通信の番号）。
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub id: i16,
    pub meta: u32,
    pub count: u8,
    /// ブロックのアイテムなら置くブロック（通信用ハッシュ）
    pub block_rid: u32,
    pub nbt: Option<Compound>,
    /// サーバーが付けた番号（ItemStackRequest で使う）
    pub stack_id: i32,
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.id == 0 || self.count == 0
    }
    /// 数と番号以外が同じか（重ねられるか）。
    pub fn same_kind(&self, o: &Stack) -> bool {
        self.id == o.id && self.meta == o.meta && self.block_rid == o.block_rid && self.nbt == o.nbt
    }
}

/// ItemInstance・Item の後ろにつく「付け足し」（NBT など）を読む。
pub fn parse_extra(b: &[u8]) -> Option<Compound> {
    let mut r = Reader::new(b);
    let len = r.i16().ok()?;
    if len == -1 {
        let _ver = r.u8().ok()?;
        nbt::read_compound(&mut r, Enc::LittleEndian).ok().filter(|c| !c.0.is_empty())
    } else {
        None
    }
}

pub fn write_extra(w: &mut Writer, nbt: &Option<Compound>, shield: bool) {
    let mut e = Writer::new();
    // CanPlaceOn・CanDestroy（/give の components）は NBT ではなく専用の欄で送る
    let list = |k: &str| -> Vec<String> {
        match nbt.as_ref().and_then(|n| n.get(k)) {
            Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect(),
            _ => vec![],
        }
    };
    let (place_on, destroy) = (list("CanPlaceOn"), list("CanDestroy"));
    // バンドルの中身と重さは送らない（窓 125 で送る。bundle.rs）
    let rest = nbt.as_ref().map(|n| {
        Compound(n.0.iter().filter(|(k, _)| k != "CanPlaceOn" && k != "CanDestroy" && k != super::bundle::CONTENT && k != super::bundle::WEIGHT).cloned().collect())
    });
    match &rest {
        Some(n) if !n.0.is_empty() => {
            e.i16(-1).u8(1);
            nbt::write_root(&mut e, Enc::LittleEndian, "", &Value::Compound(n.clone()));
        }
        _ => {
            e.i16(0);
        }
    }
    for l in [&place_on, &destroy] {
        e.u32(l.len() as u32);
        for s in l {
            e.i16(s.len() as i16).bytes(s.as_bytes());
        }
    }
    if shield {
        e.i64(0);
    }
    w.byte_slice(&e.into_inner());
}

#[derive(Clone, Debug, Default)]
pub struct ItemInfo {
    pub name: String,
    pub id: i16,
    pub max_count: u8,
    /// -1 なら耐久なし
    pub durability: i32,
    /// 道具の種類（pickaxe・axe・shovel・hoe・shears・sword）と段（1 木〜4 ダイヤ）
    pub tool: Option<(String, u8)>,
    pub attack: i32,
    /// 防具の場所（head・chest・legs・feet）と防御
    pub armour: Option<String>,
    pub defence: f32,
}

#[derive(Clone, Debug, Default)]
pub struct BlockProps {
    /// -1 なら壊せない
    pub hardness: f32,
    pub blast: f32,
    pub light: u8,
    /// None ならふつうの不透明ブロック
    pub diffuse: Option<u8>,
    pub flame: Option<[i32; 3]>,
    pub replaceable: bool,
    /// 道具 → 掘れる最低の段（0 = 素手・どれでも）
    pub harvest: Vec<(String, u8)>,
    pub effective: Vec<String>,
    /// ふつう・シルクタッチ・ハサミ のドロップ（drop_table の番号）
    pub drops: [Option<usize>; 3],
    pub xp: [i32; 2],
    /// 独自ブロックの道具ごとの速さ（addon_blocks.rs の item_specific_speeds。players.rs の break_ticks）
    pub item_speeds: Vec<(String, f32)>,
    /// 当たり判定の箱（0〜1 の座標, minX minY minZ maxX maxY maxZ）
    pub boxes: Vec<[f32; 6]>,
    /// 面が固いか（下・上・北・南・西・東）
    pub solid: [bool; 6],
}

/// ドロップの 1 つの結果（アイテム, meta, 数）と割合。
pub type Outcome = (Vec<(String, u32, u8)>, f32);

#[derive(Clone, Debug)]
pub enum Descriptor {
    Any,
    Item { name: String, meta: Option<u32> },
    Tag(String),
    Other,
}

#[derive(Clone, Debug)]
pub struct Recipe {
    pub id: String,
    pub block: String,
    pub inputs: Vec<(Descriptor, u32)>,
    pub outputs: Vec<Stack>,
    /// 形のあるレシピの幅・高さ
    pub shape: Option<(u32, u32)>,
}

pub struct Tables {
    pub items: Vec<ItemInfo>,
    by_id: HashMap<i16, usize>,
    by_name: HashMap<String, usize>,
    pub blocks: crate::game::redstone::kind::Map<u32, BlockProps>,
    pub drop_table: Vec<Vec<Outcome>>,
    pub recipes: HashMap<u32, Recipe>,
    /// クリエイティブの番号 → アイテム
    pub creative: HashMap<u32, Stack>,
    pub shield_id: i16,
    /// (アイテム, meta) → 置くブロック
    item_blocks: HashMap<(i16, u32), u32>,
    /// 作業台として開く独自ブロック（名前）
    pub workbenches: std::collections::HashSet<String>,
    /// 醸造のレシピ（CraftingData の potion: 入れる瓶の番号・meta、材料の番号・meta → できる瓶の番号・meta）
    pub brewing: Vec<Brew>,
    /// 瓶の種類を変える醸造（potion_container: 瓶の番号・材料の番号 → できる瓶の番号。meta はそのまま）
    pub brewing_containers: Vec<(i16, i16, i16)>,
    /// 行動パックのかまどのレシピ（材料の名前 → 焼き方。バニラの表より先に見る。addon_recipes.rs）
    pub smelt_pack: HashMap<String, Vec<Smelt>>,
    /// 行動パックが同じ identifier で上書きしたバニラのレシピ（minecraft:furnace_beef など。かまどの表で外す）
    pub recipe_replaced: std::collections::HashSet<String>,
    /// バンドルの番号（bundle::is_bundle を毎 tick 全員の持ち物で引くので、初めて引いたときに作る）
    pub bundle_ids: std::sync::OnceLock<std::collections::HashSet<i16>>,
}

/// かまど・燻製器・溶鉱炉の焼き方 1 つ（in_meta -1 は何でも）
#[derive(Clone, Debug)]
pub struct Smelt {
    pub id: String,
    pub in_meta: i32,
    pub out: String,
    pub out_meta: u32,
    pub count: u8,
    pub tags: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Brew {
    pub input: (i16, u32),
    pub reagent: (i16, u32),
    pub output: (i16, u32),
}

fn states_from_json(v: &serde_json::Value) -> Compound {
    let mut c = Compound::new();
    for s in v.as_array().into_iter().flatten() {
        let k = s["k"].as_str().unwrap_or("").to_string();
        let val = match s["t"].as_str() {
            Some("byte") => Value::Byte(s["v"].as_i64().unwrap_or(0) as i8),
            Some("int") => Value::Int(s["v"].as_i64().unwrap_or(0) as i32),
            _ => Value::String(s["v"].as_str().unwrap_or("").to_string()),
        };
        c.insert(k, val);
    }
    c
}

impl Tables {
    pub fn load(registry: &[crate::proto::packets::ItemEntry]) -> Self {
        Self::load_with(registry, &crate::data::vanilla().bds[&145], &HashMap::new())
    }

    /// 行動パックがあるとき: クリエイティブの一覧と、番号が変わったバニラのアイテム（前 → 後）を渡す（addon.rs）
    pub fn load_with(registry: &[crate::proto::packets::ItemEntry], creative: &[u8], remap: &HashMap<i16, i16>) -> Self {
        let v = crate::data::vanilla();
        let df: serde_json::Value = serde_json::from_slice(&v.dragonfly).expect("dragonfly.json");
        // dragonfly のアイテム（名前と meta 0）
        let mut df_items: HashMap<&str, &serde_json::Value> = HashMap::new();
        for it in df["items"].as_array().into_iter().flatten() {
            if it["meta"].as_i64().unwrap_or(0) == 0 {
                df_items.insert(it["name"].as_str().unwrap_or(""), it);
            }
        }
        let mut items = vec![];
        let mut by_id = HashMap::new();
        let mut by_name = HashMap::new();
        for e in registry {
            let d = df_items.get(e.name.as_str());
            // コンポーネントのアイテムは max_stack_size を見る
            let comp_max = e
                .data
                .compound("components")
                .and_then(|c| c.compound("item_properties"))
                .and_then(|p| p.int("max_stack_size"));
            let max_count = d.and_then(|d| d["max_count"].as_u64()).map(|x| x as i64).or(comp_max).unwrap_or(64).clamp(1, 64) as u8;
            let info = ItemInfo {
                name: e.name.clone(),
                id: e.runtime_id,
                max_count,
                // dragonfly に無い物は BDS の値（トライデント・盾・釣り竿など）
                durability: d.and_then(|d| d["durability"].as_i64()).filter(|&x| x > 0).unwrap_or(match e.name.as_str() {
                    "minecraft:trident" => 251,
                    "minecraft:mace" => 501,
                    "minecraft:shield" => 337,
                    "minecraft:fishing_rod" => 385,
                    "minecraft:carrot_on_a_stick" => 26,
                    "minecraft:warped_fungus_on_a_stick" => 101,
                    "minecraft:brush" => 65,
                    "minecraft:wolf_armor" => 65,
                    _ => -1,
                }) as i32,
                tool: d.and_then(|d| Some((d["tool"].as_str()?.to_string(), d["tier"].as_u64().unwrap_or(0) as u8))),
                // dragonfly に無い物は BDS 1.26.66 で殴って測った値 − 1（トライデント 9・メイス 6。12/8 gt-join cmb）
                attack: d.and_then(|d| d["attack"].as_i64()).unwrap_or(match e.name.as_str() {
                    "minecraft:trident" => 8,
                    "minecraft:mace" => 5,
                    _ => 0,
                }) as i32,
                armour: d.and_then(|d| d["armour"].as_str().map(|s| s.to_string())),
                defence: d.and_then(|d| d["defence"].as_f64()).unwrap_or(0.0) as f32,
            };
            by_id.insert(info.id, items.len());
            by_name.insert(info.name.clone(), items.len());
            items.push(info);
        }
        let shield_id = by_name.get("minecraft:shield").map(|&i| items[i].id).unwrap_or(i16::MIN);
        // ブロック
        let mut blocks = HashMap::new();
        for b in df["blocks"].as_array().into_iter().flatten() {
            let name = b["name"].as_str().unwrap_or("");
            let states = states_from_json(&b["states"]);
            let hash = crate::data::network_block_hash(name, &states);
            let drops = |k: &str| b["drops"][k].as_u64().map(|x| x as usize);
            let p = BlockProps {
                hardness: b["hardness"].as_f64().unwrap_or(-1.0) as f32,
                blast: b["blast"].as_f64().unwrap_or(0.0) as f32,
                light: b["light"].as_u64().unwrap_or(0) as u8,
                diffuse: b["diffuse"].as_u64().map(|x| x as u8),
                flame: b["flame"].as_array().map(|a| [a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32, a[2].as_i64().unwrap_or(0) as i32]),
                replaceable: b["replaceable"].as_bool().unwrap_or(false),
                harvest: b["harvest"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0) as u8)).collect()).unwrap_or_default(),
                effective: b["effective"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                drops: [drops("hand"), drops("silk"), drops("shears")],
                xp: [b["xp"][0].as_i64().unwrap_or(0) as i32, b["xp"][1].as_i64().unwrap_or(0) as i32],
                item_speeds: vec![],
                boxes: b["boxes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| {
                        let mut a = [0f32; 6];
                        for (i, v) in a.iter_mut().enumerate() {
                            *v = x[i].as_f64().unwrap_or(0.0) as f32;
                        }
                        a
                    })
                    .collect(),
                solid: {
                    let mut a = [false; 6];
                    for (i, v) in a.iter_mut().enumerate() {
                        *v = b["solid"][i].as_bool().unwrap_or(false);
                    }
                    a
                },
            };
            // 26.70 で増えた状態（dragonfly の表には無い）: どちらの値にも同じ性質を付ける
            match crate::data::added_state(name).filter(|k| states.get(k).is_none()) {
                Some(k) => {
                    for v in 0..2 {
                        let mut s = states.clone();
                        s.insert(k, crate::proto::nbt::Value::Byte(v));
                        blocks.insert(crate::data::network_block_hash(name, &s), p.clone());
                    }
                }
                None => {
                    blocks.insert(hash, p);
                }
            }
        }
        let drop_table = df["drop_table"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|oc| {
                oc.as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| {
                        let items = o["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|i| (i["name"].as_str().unwrap_or("").to_string(), i["meta"].as_u64().unwrap_or(0) as u32, i["count"].as_u64().unwrap_or(1) as u8))
                            .collect();
                        (items, o["p"].as_f64().unwrap_or(0.0) as f32)
                    })
                    .collect()
            })
            .collect();
        let mut t = Tables { items, by_id, by_name, blocks: blocks.into_iter().collect(), drop_table, recipes: HashMap::new(), creative: HashMap::new(), shield_id, item_blocks: HashMap::new(), workbenches: Default::default(), brewing: vec![], brewing_containers: vec![], smelt_pack: HashMap::new(), recipe_replaced: Default::default(), bundle_ids: Default::default() };
        t.load_recipes(&v.recipes, remap);
        t.load_creative(creative);
        for c in t.creative.values() {
            if c.block_rid != 0 {
                t.item_blocks.entry((c.id, c.meta)).or_insert(c.block_rid);
            }
        }
        t
    }

    fn load_recipes(&mut self, json: &[u8], remap: &HashMap<i16, i16>) {
        let rm = |id: i16| remap.get(&id).copied().unwrap_or(id);
        let r: serde_json::Value = serde_json::from_slice(json).expect("recipes.json");
        let desc = |d: &serde_json::Value| -> (Descriptor, u32) {
            let c = d["Count"].as_u64().unwrap_or(0) as u32;
            let dd = &d["Descriptor"];
            let de = if let Some(n) = dd["Name"].as_str() {
                let m = dd["MetadataValue"].as_u64().unwrap_or(0) as u32;
                Descriptor::Item { name: n.to_string(), meta: if m == 32767 { None } else { Some(m) } }
            } else if let Some(nid) = dd["NetworkID"].as_i64() {
                let m = dd["MetadataValue"].as_u64().unwrap_or(0) as u32;
                let name = self.by_id.get(&rm(nid as i16)).map(|&i| self.items[i].name.clone()).unwrap_or_default();
                Descriptor::Item { name, meta: if m == 32767 { None } else { Some(m) } }
            } else if let Some(t) = dd["Tag"].as_str() {
                Descriptor::Tag(t.to_string())
            } else if c == 0 {
                Descriptor::Any
            } else {
                Descriptor::Other
            };
            (de, c)
        };
        let out = |o: &serde_json::Value| Stack {
            id: rm(o["NetworkID"].as_i64().unwrap_or(0) as i16),
            meta: o["MetadataValue"].as_u64().unwrap_or(0) as u32,
            count: o["Count"].as_u64().unwrap_or(1) as u8,
            block_rid: o["BlockRuntimeID"].as_u64().unwrap_or(0) as u32,
            nbt: None,
            stack_id: 0,
        };
        for kind in ["shaped", "shapeless", "user_data_shapeless", "shaped_chemistry", "shapeless_chemistry"] {
            for x in r[kind].as_array().into_iter().flatten() {
                let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
                let shape = x["Width"].as_u64().map(|w| (w as u32, x["Height"].as_u64().unwrap_or(1) as u32));
                self.recipes.insert(
                    nid as u32,
                    Recipe {
                        id: x["RecipeID"].as_str().unwrap_or("").to_string(),
                        block: x["Block"].as_str().unwrap_or("").to_string(),
                        inputs: x["Input"].as_array().into_iter().flatten().map(desc).collect(),
                        outputs: x["Output"].as_array().into_iter().flatten().map(out).collect(),
                        shape,
                    },
                );
            }
        }
        // 地図製作台の特別なレシピ（multi。番号は BDS のまま。中身は inventory.rs の cartography が作る）
        // UUID の意味は PocketMine-MP の MultiRecipe の表による
        for x in r["multi"].as_array().into_iter().flatten() {
            let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
            let kind = match x["UUID"].as_str().unwrap_or("") {
                "442d85ed-8272-4543-a6f1-418f90ded05d" => "cartography_clone",
                "8b36268c-1829-483c-a0f1-993b7156a8f2" => "cartography_extend",
                "98c84b38-1085-46bd-b1ce-dd38c159e6cc" => "cartography_upgrade",
                "602234e4-cac1-4353-8bb7-b1ebff70024b" => "cartography_lock",
                // 作業台の特別なもの（盾の模様・旗の写しなど。inventory.rs の crafting_multi が並べた物で決める）
                _ => "crafting_multi",
            };
            let block = if kind == "crafting_multi" { "crafting_table" } else { "cartography_table" };
            self.recipes.insert(nid as u32, Recipe { id: kind.to_string(), block: block.into(), inputs: vec![], outputs: vec![], shape: None });
        }
        // 鍛冶台の装飾（出来上がりは元の防具に tag.Trim。inventory.rs の smithing）
        for x in r["smithing_trim"].as_array().into_iter().flatten() {
            let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
            self.recipes.insert(
                nid as u32,
                Recipe { id: x["RecipeID"].as_str().unwrap_or("").to_string(), block: x["Block"].as_str().unwrap_or("").to_string(), inputs: vec![desc(&x["Template"]), desc(&x["Base"]), desc(&x["Addition"])], outputs: vec![], shape: None },
            );
        }
        // 醸造台
        let id = |v: &serde_json::Value| rm(v.as_i64().unwrap_or(0) as i16);
        let meta = |v: &serde_json::Value| v.as_u64().unwrap_or(0) as u32;
        for x in r["potion"].as_array().into_iter().flatten() {
            self.brewing.push(Brew {
                input: (id(&x["InputPotionID"]), meta(&x["InputPotionMetadata"])),
                reagent: (id(&x["ReagentItemID"]), meta(&x["ReagentItemMetadata"])),
                output: (id(&x["OutputPotionID"]), meta(&x["OutputPotionMetadata"])),
            });
        }
        for x in r["potion_container"].as_array().into_iter().flatten() {
            self.brewing_containers.push((id(&x["InputItemID"]), id(&x["ReagentItemID"]), id(&x["OutputItemID"])));
        }
        for kind in ["smithing_transform"] {
            for x in r[kind].as_array().into_iter().flatten() {
                let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
                self.recipes.insert(
                    nid as u32,
                    Recipe {
                        id: x["RecipeID"].as_str().unwrap_or("").to_string(),
                        block: x["Block"].as_str().unwrap_or("").to_string(),
                        inputs: vec![desc(&x["Template"]), desc(&x["Base"]), desc(&x["Addition"])],
                        outputs: vec![out(&x["Result"])],
                        shape: None,
                    },
                );
            }
        }
    }

    /// BDS の CreativeContent: groups（u8 category・string・Item）, items（varu32 番号・Item・varu32 group）
    fn load_creative(&mut self, body: &[u8]) {
        let mut r = Reader::new(body);
        let read_item = |r: &mut Reader| -> crate::proto::io::Result<Stack> {
            let id = r.vari32()? as i16;
            let count = r.u16()? as u8;
            let meta = r.varu32()?;
            let block_rid = r.vari32()? as u32;
            let extra = r.byte_slice()?;
            Ok(Stack { id, meta, count, block_rid, nbt: parse_extra(extra), stack_id: 0 })
        };
        let res = (|| -> crate::proto::io::Result<()> {
            let ng = r.varu32()?;
            for _ in 0..ng {
                r.u8()?;
                r.string()?;
                read_item(&mut r)?;
            }
            let n = r.varu32()?;
            for _ in 0..n {
                let cid = r.varu32()?;
                let it = read_item(&mut r)?;
                r.varu32()?;
                self.creative.insert(cid, it);
            }
            Ok(())
        })();
        if let Err(e) = res {
            eprintln!("クリエイティブの一覧を読めない: {e}");
        }
    }

    pub fn info(&self, id: i16) -> Option<&ItemInfo> {
        self.by_id.get(&id).map(|&i| &self.items[i])
    }
    pub fn by_name_mut(&mut self, name: &str) -> Option<&mut ItemInfo> {
        self.by_name.get(name).map(|&i| &mut self.items[i])
    }
    /// (アイテム, meta) → 置くブロック を足す（addon.rs）
    pub fn add_item_block(&mut self, id: i16, meta: u32, block: u32) {
        self.item_blocks.entry((id, meta)).or_insert(block);
    }
    pub fn by_name(&self, name: &str) -> Option<&ItemInfo> {
        self.by_name.get(name).map(|&i| &self.items[i])
    }
    pub fn max_count(&self, id: i16) -> u8 {
        self.info(id).map(|i| i.max_count).unwrap_or(64)
    }
    pub fn name(&self, id: i16) -> &str {
        self.info(id).map(|i| i.name.as_str()).unwrap_or("minecraft:air")
    }
}

/// 小さな乱数（xorshift）。ドロップや向きのばらつきに使う。
pub struct Rng(u64);

impl Rng {
    pub fn new() -> Self {
        let mut b = [0u8; 8];
        let _ = getrandom::fill(&mut b);
        Rng(u64::from_le_bytes(b) | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// 0 以上 1 未満
    pub fn f32(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// 決まった種から（エンチャントテーブルの候補を、見せた物と付ける物でそろえる）
    pub fn seeded(seed: u64) -> Self {
        let mut r = Rng(seed | 1);
        for _ in 0..4 {
            r.next();
        }
        r
    }
    /// 0 以上 n 未満（n <= 0 なら 0）
    pub fn below(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        (self.next() % n as u64) as i32
    }
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

impl Tables {
    /// 当たり判定のある箱（ブロックの性質が分からなければ丸ごと 1 つ）。
    pub fn boxes(&self, hash: u32, air: u32) -> Vec<[f32; 6]> {
        if hash == air {
            return vec![];
        }
        match self.blocks.get(&hash) {
            Some(p) => p.boxes.clone(),
            None => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    /// 壊したときのドロップ（持っている道具で）。
    /// 爆発で壊れたブロックの落とす物（道具・シルクタッチを問わない通常のドロップ。経験値なし）
    pub fn drops_explosion(&self, hash: u32, rng: &mut Rng) -> Vec<Stack> {
        let Some(p) = self.blocks.get(&hash) else { return vec![] };
        let Some(idx) = p.drops[0] else { return vec![] };
        self.pick_drops(idx, rng)
    }

    fn pick_drops(&self, idx: usize, rng: &mut Rng) -> Vec<Stack> {
        let table = &self.drop_table[idx];
        let mut x = rng.f32();
        let mut chosen = table.last();
        for o in table {
            if x < o.1 {
                chosen = Some(o);
                break;
            }
            x -= o.1;
        }
        let mut out = vec![];
        for (name, meta, count) in chosen.map(|c| c.0.clone()).unwrap_or_default() {
            let Some(info) = self.by_name(&name) else { continue };
            // ブロックのアイテムなら、置くブロックの番号も付ける
            let block_rid = self.item_block(&name, meta);
            out.push(Stack { id: info.id, meta, count, block_rid, nbt: None, stack_id: 0 });
        }
        out
    }

    pub fn drops_for(&self, hash: u32, held: Option<&Stack>, rng: &mut Rng) -> (Vec<Stack>, i32) {
        let Some(p) = self.blocks.get(&hash) else { return (vec![], 0) };
        let tool = held.and_then(|h| self.info(h.id)).and_then(|i| i.tool.clone());
        let shears = held.map(|h| self.name(h.id) == "minecraft:shears").unwrap_or(false);
        let silk = held.and_then(|h| h.nbt.as_ref()).is_some_and(has_silk_touch);
        // 掘れるか
        let harvest = p.harvest.iter().any(|(k, lv)| {
            k == "hand"
                || (k == "shears" && shears)
                || tool.as_ref().is_some_and(|(t, tier)| t == k && *tier >= *lv)
        });
        if !harvest {
            return (vec![], 0);
        }
        let which = if shears && p.harvest.iter().any(|(k, _)| k == "shears") && p.effective.iter().any(|e| e == "shears") {
            2
        } else if silk {
            1
        } else {
            0
        };
        let Some(idx) = p.drops[which].or(p.drops[0]) else { return (vec![], 0) };
        let out = self.pick_drops(idx, rng);
        let xp = if silk { 0 } else { rng.range(p.xp[0], p.xp[1]) };
        (out, xp)
    }

    /// アイテムの名前から、置くブロックの番号（クリエイティブの一覧に同じ物があればそれ）。
    /// ブロック → そのアイテム（同じ名前のアイテム、無ければそのブロックを置くアイテム）
    pub fn pick_item(&self, block: u32, blocks: &crate::data::Blocks) -> Option<Stack> {
        let name = blocks.by_hash(block).map(|b| b.name.clone())?;
        let mk = |id: i16, meta: u32, rid: u32| Stack { id, meta, count: 1, block_rid: rid, nbt: None, stack_id: 0 };
        if let Some(i) = self.by_name(&name) {
            let rid = self.item_blocks.get(&(i.id, 0)).copied().unwrap_or(block);
            return Some(mk(i.id, 0, rid));
        }
        let ((id, meta), _) = self.item_blocks.iter().find(|(_, b)| blocks.by_hash(**b).is_some_and(|x| x.name == name))?;
        Some(mk(*id, *meta, self.item_block(self.name(*id), *meta)))
    }

    pub fn item_block(&self, name: &str, meta: u32) -> u32 {
        let Some(info) = self.by_name(name) else { return 0 };
        self.item_blocks.get(&(info.id, meta)).copied().unwrap_or(0)
    }
}

/// エンチャントにシルクタッチ（id 16）があるか。
pub fn has_silk_touch(nbt: &Compound) -> bool {
    match nbt.get("ench") {
        Some(Value::List(_, l)) => l.iter().any(|e| matches!(e, Value::Compound(c) if c.int("id") == Some(16))),
        _ => false,
    }
}
