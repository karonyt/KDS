//! バニラのブロック状態とアイテムの表（Dragonfly の assets、MIT）。

use crate::proto::io::Reader;
use crate::proto::nbt::{self, Compound, Enc, Value};
use crate::proto::packets::ItemEntry;
use std::collections::HashMap;

/// BDS から写したパケット（id, ファイル名）。data/vanilla/<版>/bds/ にある。
pub const BDS_PACKETS: &[(u32, &str)] = &[
    (11, "011_StartGame.bin"),
    (29, "029_UpdateAttributes.bin"),
    (39, "039_SetActorData.bin"),
    (52, "052_CraftingData.bin"),
    (72, "072_GameRulesChanged.bin"),
    (76, "076_AvailableCommands.bin"),
    (119, "119_AvailableActorIdentifiers.bin"),
    (122, "122_BiomeDefinitionList.bin"),
    (145, "145_CreativeContent.bin"),
    // 165 だけは 1 つのパケットではなく、BDS が入室時に送る SyncActorProperty（13 個）を [varuint 長さ][中身] で並べたもの（bds_packets_multi）
    (165, "165_SyncActorProperty.bin"),
    (160, "160_PlayerFog.bin"),
    (162, "162_ItemRegistry.bin"),
    (187, "187_UpdateAbilities.bin"),
    (188, "188_UpdateAdventureSettings.bin"),
    (198, "198_CameraPresets.bin"),
    (199, "199_UnlockedRecipes.bin"),
    (302, "302_TrimData.bin"),
    (313, "313_JigsawStructureData.bin"),
    (320, "320_CameraAimAssistPresets.bin"),
    (337, "337_VoxelShapes.bin"),
    (338, "338_CameraSpline.bin"),
    (344, "344_SyncWorldClocks.bin"),
];

/// 版ごとのバニラのデータ。既定は data/vanilla/<版>/ を埋め込んだもの。
/// KARO_VANILLA_DIR=<フォルダ> で、ビルドし直さずに別の版のデータへ差し替えられる。
pub struct VanillaData {
    pub game_version: String,
    pub protocol: i32,
    pub dir: String,
    pub block_states: std::borrow::Cow<'static, [u8]>,
    pub data_driven_blocks: std::borrow::Cow<'static, [u8]>,
    /// BDS が送ったパケットの中身（ヘッダ無し）
    pub bds: HashMap<u32, std::borrow::Cow<'static, [u8]>>,
    /// dragonfly から書き出した振る舞いの表（tools/df-export）
    pub dragonfly: std::borrow::Cow<'static, [u8]>,
    /// BDS のレシピ（tools/capture-bds decode）
    pub recipes: std::borrow::Cow<'static, [u8]>,
    /// BDS の behavior_packs を展開したフォルダ（埋め込みのときは None）
    pub bp_dir: Option<std::path::PathBuf>,
}

const EMBED_DIR: &str = "data/vanilla/1.26.66";
macro_rules! embedded {
    ($f:literal) => {
        include_bytes!(concat!("../data/vanilla/1.26.66/", $f))
    };
}

fn embedded_bds(name: &str) -> &'static [u8] {
    macro_rules! files {
        ($($f:literal),*) => {
            match name {
                $($f => &include_bytes!(concat!("../data/vanilla/1.26.66/bds/", $f))[..],)*
                _ => panic!("埋め込みに無い: {name}"),
            }
        };
    }
    files!(
        "011_StartGame.bin", "029_UpdateAttributes.bin", "039_SetActorData.bin", "052_CraftingData.bin", "072_GameRulesChanged.bin",
        "076_AvailableCommands.bin", "119_AvailableActorIdentifiers.bin", "122_BiomeDefinitionList.bin", "145_CreativeContent.bin",
        "165_SyncActorProperty.bin", "160_PlayerFog.bin", "162_ItemRegistry.bin", "187_UpdateAbilities.bin", "188_UpdateAdventureSettings.bin", "198_CameraPresets.bin",
        "199_UnlockedRecipes.bin", "302_TrimData.bin", "313_JigsawStructureData.bin", "320_CameraAimAssistPresets.bin", "337_VoxelShapes.bin",
        "338_CameraSpline.bin", "344_SyncWorldClocks.bin"
    )
}

pub fn vanilla() -> &'static VanillaData {
    static V: std::sync::OnceLock<VanillaData> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        use std::borrow::Cow;
        let mut bds = HashMap::new();
        let (dir, ver, bs, dd, df, rc, bp_dir) = match std::env::var("KARO_VANILLA_DIR") {
            Ok(d) => {
                let rd = |f: &str| std::fs::read(std::path::Path::new(&d).join(f)).unwrap_or_else(|e| panic!("{d}/{f}: {e}"));
                for (id, f) in BDS_PACKETS {
                    bds.insert(*id, Cow::Owned(rd(&format!("bds/{f}"))));
                }
                (
                    d.clone(),
                    rd("version.json"),
                    Cow::Owned(rd("block_states.nbt")),
                    Cow::Owned(rd("data_driven_blocks.nbt")),
                    Cow::Owned(rd("dragonfly.json")),
                    Cow::Owned(rd("recipes.json")),
                    Some(std::path::Path::new(&d).join("bp")),
                )
            }
            Err(_) => {
                for (id, f) in BDS_PACKETS {
                    bds.insert(*id, Cow::Borrowed(embedded_bds(f)));
                }
                (
                    format!("(埋め込み) {EMBED_DIR}"),
                    embedded!("version.json").to_vec(),
                    Cow::Borrowed(&embedded!("block_states.nbt")[..]),
                    Cow::Borrowed(&embedded!("data_driven_blocks.nbt")[..]),
                    Cow::Borrowed(&embedded!("dragonfly.json")[..]),
                    Cow::Borrowed(&embedded!("recipes.json")[..]),
                    None,
                )
            }
        };
        let v: serde_json::Value = serde_json::from_slice(&ver).expect("version.json");
        VanillaData {
            game_version: v["game_version"].as_str().expect("game_version").to_string(),
            protocol: v["protocol"].as_i64().expect("protocol") as i32,
            dir,
            block_states: bs,
            data_driven_blocks: dd,
            bds,
            dragonfly: df,
            recipes: rc,
            bp_dir,
        }
    })
}

/// BDS から写したパケットを、ヘッダを付けて送れる形にする。
pub fn bds_packet(id: u32) -> Vec<u8> {
    let body = vanilla().bds.get(&id).unwrap_or_else(|| panic!("BDS のパケット {id} が無い"));
    crate::proto::packets::packet(id, |w| {
        w.bytes(body);
    })
}

/// 並べて保存したパケット（165 SyncActorProperty）を 1 つずつの中身に分ける。
pub fn bds_packets_multi(id: u32) -> Vec<&'static [u8]> {
    let Some(b) = vanilla().bds.get(&id) else { return vec![] };
    let b: &'static [u8] = b.as_ref();
    let mut out = vec![];
    let mut r = Reader::new(b);
    while let Ok(n) = r.varu32() {
        let Ok(x) = r.take(n as usize) else { break };
        out.push(x);
    }
    out
}

/// 1.26 から、バニラにもデータで定義されたブロックがある（コンクリートの階段など）。
/// BDS と同じく StartGame で送る（名前, components の NBT）。
pub fn vanilla_data_driven_blocks() -> Vec<(String, Compound)> {
    let c = nbt::read_compound(&mut Reader::new(&vanilla().data_driven_blocks), Enc::LittleEndian).expect("data_driven_blocks.nbt");
    let mut out = vec![];
    if let Some(Value::List(_, l)) = c.get("blocks") {
        for b in l {
            if let Value::Compound(b) = b {
                if let (Some(n), Some(comp)) = (b.str("name"), b.compound("components")) {
                    out.push((n.to_string(), comp.clone()));
                }
            }
        }
    }
    out
}

pub struct BlockState {
    pub name: String,
    pub states: Compound,
    pub version: i32,
    pub network_hash: u32,
}

pub struct Blocks {
    pub states: Vec<BlockState>,
    by_key: HashMap<String, usize>,
    by_hash: HashMap<u32, usize>,
}

/// 名前と状態から、表を引くための鍵（状態は名前順）。
pub fn state_key(name: &str, states: &Compound) -> String {
    let mut ks: Vec<&(String, Value)> = states.0.iter().collect();
    ks.sort_by(|a, b| a.0.cmp(&b.0));
    let mut s = String::from(name);
    for (k, v) in ks {
        s.push('|');
        s.push_str(k);
        s.push('=');
        match v {
            Value::String(x) => s.push_str(x),
            Value::Byte(x) => s.push_str(&x.to_string()),
            Value::Short(x) => s.push_str(&x.to_string()),
            Value::Int(x) => s.push_str(&x.to_string()),
            other => s.push_str(&format!("{other:?}")),
        }
    }
    s
}

/// ブロックの通信用ハッシュ（UseBlockNetworkIDHashes）。状態を名前順にした LittleEndian NBT の FNV-1a 32。
/// dragonfly server/world/network_block_hash.go と同じ。
/// 統合版 26.70 で、もとからあるブロックに増えた状態（どれも byte で、既定は 0）。表には tools/build-all/patch-states-2670.py が足す。
/// 外から来る古い形（dragonfly の性質の表・Java との対応表・古いワールドの状態）に補うときに使う。
/// BDS 1.26.70.3 に全ブロックを setblock させ、返った番号が表に無かったものを調べた（12/10）。
pub fn added_state(name: &str) -> Option<&'static str> {
    match name {
        "minecraft:unpowered_repeater" | "minecraft:powered_repeater" => Some("locked"),
        "minecraft:scaffolding" => Some("bottom"),
        _ => None,
    }
}

pub fn network_block_hash(name: &str, states: &Compound) -> u32 {
    if name == "minecraft:unknown" {
        return 0xffff_fffe;
    }
    let mut ks: Vec<&(String, Value)> = states.0.iter().collect();
    ks.sort_by(|a, b| a.0.cmp(&b.0));
    let mut d: Vec<u8> = vec![10, 0, 0, 8];
    let ws = |d: &mut Vec<u8>, s: &str| {
        d.extend_from_slice(&(s.len() as u16).to_le_bytes());
        d.extend_from_slice(s.as_bytes());
    };
    ws(&mut d, "name");
    ws(&mut d, name);
    d.push(10);
    ws(&mut d, "states");
    for (k, v) in ks {
        match v {
            Value::String(x) => {
                d.push(8);
                ws(&mut d, k);
                ws(&mut d, x);
            }
            Value::Byte(x) => {
                d.push(1);
                ws(&mut d, k);
                d.push(*x as u8);
            }
            Value::Short(x) => {
                d.push(2);
                ws(&mut d, k);
                d.extend_from_slice(&x.to_le_bytes());
            }
            Value::Int(x) => {
                d.push(3);
                ws(&mut d, k);
                d.extend_from_slice(&x.to_le_bytes());
            }
            _ => panic!("network_block_hash: 扱えない型 {k}"),
        }
    }
    d.push(0);
    d.push(0);
    let mut h: u32 = 0x811c_9dc5;
    for b in d {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

impl Blocks {
    pub fn load() -> Self {
        let mut r = Reader::new(&vanilla().block_states);
        let mut states = vec![];
        let mut by_key = HashMap::new();
        let mut by_hash = HashMap::new();
        while r.remaining() > 0 {
            let c = nbt::read_compound(&mut r, Enc::Network).expect("block_states.nbt");
            let name = c.str("name").unwrap().to_string();
            let st = c.compound("states").cloned().unwrap_or_default();
            let version = c.int("version").unwrap_or(0) as i32;
            let network_hash = network_block_hash(&name, &st);
            by_key.insert(state_key(&name, &st), states.len());
            by_hash.insert(network_hash, states.len());
            states.push(BlockState { name, states: st, version, network_hash });
        }
        Self { states, by_key, by_hash }
    }

    /// 行動パックの独自ブロックの状態を足す（addon.rs）。番号はハッシュなので並びは関係ない。
    pub fn add(&mut self, name: &str, states: Compound) {
        let network_hash = network_block_hash(name, &states);
        self.by_key.insert(state_key(name, &states), self.states.len());
        self.by_hash.insert(network_hash, self.states.len());
        self.states.push(BlockState { name: name.to_string(), states, version: 0, network_hash });
    }

    pub fn by_hash(&self, h: u32) -> Option<&BlockState> {
        self.by_hash.get(&h).map(|&i| &self.states[i])
    }

    pub fn find(&self, name: &str, states: &Compound) -> Option<&BlockState> {
        self.by_key.get(&state_key(name, states)).map(|&i| &self.states[i])
    }

    /// 読み替え（src/world/upgrade.rs）までして、状態がぴったり合うものだけ（ワールドのチャンク用。合わなければ表より新しい版として扱う）
    pub fn resolve_exact(&self, name: &str, states: &Compound, version: i32) -> Option<&BlockState> {
        if let Some(b) = self.find(name, states) {
            return Some(b);
        }
        let full = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        let (n, st) = crate::world::upgrade::upgrade(&full, states, version)?;
        self.find(&n, &st)
    }

    /// 名前と状態から引く。**古いブロックの読み替えはここだけ**（構造物・ワールドの古いチャンク・コマンドの名前）:
    /// 表に無ければ src/world/upgrade.rs（BDS と同じ読み替え表）で今の名前・状態にしてから引き、
    /// 状態が足りない・余るときは同じ名前でいちばん多く状態が合うもの。`version` はブロックの NBT の version（無ければ 0）。
    pub fn resolve(&self, name: &str, states: &Compound, version: i32) -> Option<&BlockState> {
        if let Some(b) = self.resolve_exact(name, states, version) {
            return Some(b);
        }
        let full = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
        // 状態の足りない古い名前は、1.12 の既定（meta 0）で埋めてから読み替える（BDS: planks → oak_planks・wool → white_wool・
        // log + old_log_type だけ → pillar_axis y）。型の合わない値は捨てる（BDS: wool + color 3 → white_wool）。
        // 今もある名前（chest など）は埋めない（1.12 の状態が今の状態を上書きしてしまう）。
        let old = if self.default_of(&full).is_none() { crate::world::upgrade::legacy_defaults(&full) } else { None };
        let filled = old.map(|d| {
            let mut m = d.clone();
            for (k, v) in &states.0 {
                if m.get(k).is_none_or(|o| std::mem::discriminant(o) == std::mem::discriminant(v)) {
                    m.insert(k.clone(), v.clone());
                }
            }
            m
        });
        let (states, version) = match &filled {
            Some(m) => {
                let v = crate::world::upgrade::legacy_version();
                if let Some(b) = self.resolve_exact(&full, m, v) {
                    return Some(b);
                }
                (m, v)
            }
            None => (states, version),
        };
        let up = crate::world::upgrade::upgrade(&full, states, version);
        let (n, st) = up.as_ref().map(|(n, s)| (n.as_str(), s)).unwrap_or((full.as_str(), states));
        // 同じ名前でいちばん多く状態が合うもの（同じ数なら先に載っているもの＝既定に近いもの）
        let mut best: Option<(&BlockState, usize)> = None;
        for b in self.states.iter().filter(|b| b.name == n) {
            let hit = st.0.iter().filter(|(k, v)| b.states.get(k) == Some(v)).count();
            if best.is_none_or(|(_, h)| hit > h) {
                best = Some((b, hit));
            }
        }
        best.map(|(b, _)| b)
    }

    /// 状態を省いた名前だけで引く（最初に載っている状態＝既定に近いもの）。
    pub fn default_of(&self, name: &str) -> Option<&BlockState> {
        self.states.iter().find(|s| s.name == name)
    }
}

/// アイテムの表（BDS の ItemRegistry から）。
pub fn vanilla_items() -> Vec<ItemEntry> {
    let mut r = Reader::new(&vanilla().bds[&162]);
    let n = r.varu32().expect("ItemRegistry");
    let mut out = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let name = r.string().expect("ItemRegistry name");
        let runtime_id = r.u16().expect("rid") as i16;
        let component_based = r.bool().expect("cb");
        let version = r.vari32().expect("ver");
        let data = nbt::read_compound(&mut r, Enc::Network).expect("ItemRegistry nbt");
        out.push(ItemEntry { name, runtime_id, component_based, version, data });
    }
    out.sort_by_key(|i| i.runtime_id);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loads() {
        let b = Blocks::load();
        assert!(b.states.len() > 10_000, "{}", b.states.len());
        let air = b.default_of("minecraft:air").unwrap();
        assert!(air.states.0.is_empty());
        let items = vanilla_items();
        assert!(items.len() > 1000);
        assert!(items.iter().any(|i| i.name == "minecraft:stone"));
    }
}

#[cfg(test)]
mod hash_dump {
    /// KARO_HASH_DUMP=1 のときだけ、Go の結果と突き合わせる表を出す。
    #[test]
    fn dump() {
        if std::env::var("KARO_HASH_DUMP").is_err() {
            return;
        }
        let b = super::Blocks::load();
        for (i, s) in b.states.iter().enumerate() {
            if i % 997 == 0 || s.name == "minecraft:grass_block" || s.name == "minecraft:stone" || s.name == "minecraft:air" {
                println!("HASH {i} {} {}", s.name, s.network_hash);
            }
        }
    }
}


/// CreativeContent（BDS のものをそのまま）。返すのは (パケット, アイテム数)。
pub fn creative_content(_items: &[crate::proto::packets::ItemEntry]) -> (Vec<u8>, usize) {
    let body = &vanilla().bds[&145];
    // groups を飛ばして items の数を読む（数だけ知りたい）
    (bds_packet(145), body.len())
}
