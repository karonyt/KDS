//! 地形生成（まだ作られていないチャンクを作る）。
//!
//! 地上は 1.18 からの形（統合版も Java 版と同じ計算）: 多重ノイズのバイオーム・密度関数の地形・洞窟（チーズ・スパゲッティ・ヌードル）・
//! 帯水層・鉱脈・地表の規則。そのあと地物（鉱石・木・草花・雪と氷）を置く。
//! 値は data/vanilla/1.26.66/worldgen.json.gz（tools/worldgen-data.py が Java 版の jar から作る）。
//!
//! - terrain.rs: 1 段目（岩・水・溶岩・鉱脈・バイオーム・地表）
//! - feature.rs: 2 段目（地物。となり 8 チャンクの 1 段目も見て、はみ出す木なども同じに置く）
//! - pool.rs: 別スレッドで作る（数は上限つき）・1 段目の写しを少し覚える（160 個、約 32MB）
//! - carver.rs: 古い形の洞窟・峡谷
//! - server.rs: サーバーとのつなぎ（level.dat の Generator でバニラ／フラット／作らないを分ける）
//! - bedrock.rs: Java の名前 → 統合版のブロック

mod bds_tables;
pub mod bedrock;
pub mod biome;
pub mod blocks;
pub mod carver;
pub mod custom_biome;
pub mod pack_feature;
pub mod density;
pub mod end;
pub mod feature;
pub mod terrain;
pub mod noise;
pub mod pool;
pub mod rand;
pub mod server;
pub mod spawn;
pub mod structure;
pub mod template;
pub mod surface;

use serde_json::Value;
use std::sync::OnceLock;

pub(crate) fn gen_way_below() -> i32 {
    -32512
}

/// 地形の表（Java 版の jar から作ったもの。ネザーの飾りは統合版に合わせて書き換える）
pub fn data() -> &'static Value {
    static D: OnceLock<Value> = OnceLock::new();
    D.get_or_init(|| {
        // KARO_WORLDGEN_DATA: 別の worldgen.json.gz を読む（tools/worldgen-data.py で作り直したものを、作り直さずに比べるため）。書き換えずにそのまま使う
        let file = std::env::var("KARO_WORLDGEN_DATA").ok().and_then(|p| std::fs::read(p).ok());
        let mut d = raw_data(file.as_deref());
        if file.is_none() {
            bds_tables::patch(&mut d);
        }
        d
    })
}

fn raw_data(file: Option<&[u8]>) -> Value {
    let raw: &[u8] = file.unwrap_or(include_bytes!("../../data/vanilla/1.26.66/worldgen.json.gz"));
    let mut s = String::new();
    use std::io::Read;
    flate2::read::GzDecoder::new(raw).read_to_string(&mut s).expect("worldgen.json.gz");
    serde_json::from_str(&s).expect("worldgen.json")
}

/// 作ったチャンク（統合版へ渡す前の形）
pub struct Generated {
    pub cx: i32,
    pub cz: i32,
    pub min_y: i32,
    pub height: i32,
    /// (x*16+z)*height + (y-min_y) の生成ブロック番号（blocks.rs の表）
    pub blocks: Vec<u16>,
    /// 2 層目（水の中の海草など。統合版は水を 2 層目に持つ）。無ければ空
    pub water_layer: Vec<(u16, u16)>,
    /// ブロックごとの Java バイオーム番号（blocks と同じ並び）
    pub biomes: Vec<u16>,
    /// 空気でないいちばん上の y+1
    pub heights: [i16; 256],
    /// 構造物の箱の中身（宝箱・スポナー）。このチャンクの中だけ
    pub block_entities: Vec<([i32; 3], structure::Be)>,
    /// 構造物のエンティティ（このチャンクの中のもの）
    pub entities: Vec<structure::Ent>,
}

/// 世界 1 つの地上の生成器
pub struct Overworld {
    pub dim: terrain::Dimension,
    pub reg: blocks::BlockReg,
    pub features: feature::Features,
    pub carvers: carver::Carvers,
    pub structures: structure::Structures,
    pub seed: i64,
    /// 0 地上・1 ネザー・2 エンド（統合版の次元の番号）
    pub kind: i32,
}

impl Overworld {
    pub fn new(seed: i64) -> Self {
        Self::new_dim(seed, 0)
    }

    /// 次元ごと（0 地上・1 ネザー・2 エンド）。ネザーとエンドは Java の noise_settings（legacy_random_source）
    pub fn new_dim(seed: i64, kind: i32) -> Self {
        let d = data();
        let mut reg = blocks::BlockReg::new();
        let key = match kind {
            1 => "minecraft:nether",
            2 => "minecraft:end",
            _ => "minecraft:overworld",
        };
        let dim = terrain::Dimension::new(d, key, key, seed, &mut reg);
        let carvers = carver::Carvers::new(d, &dim, &mut reg, seed);
        let structures = structure::Structures::new(d, &dim, &mut reg, seed, kind);
        let features = feature::Features::new(d, &dim, &mut reg, seed);
        Overworld { dim, reg, features, carvers, structures, seed, kind }
    }

    /// 1 段目（地物の前）
    pub fn proto(&self, cx: i32, cz: i32) -> terrain::Proto {
        let hook = |d: &terrain::Dimension, ctx: &mut density::Ctx, aq: &mut terrain::Aquifer, p: &mut terrain::Proto| self.carvers.carve(d, ctx, aq, p);
        let beard = self.structures.beard(&self.dim, cx, cz);
        self.dim.proto_beard(cx, cz, Some(&hook), beard.as_ref())
    }
}
