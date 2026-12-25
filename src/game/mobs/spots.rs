//! 数の少ない「動くブロック」の一覧（プレイヤーの近くのチャンクだけ）: スカルクセンサー・シュリーカー・触媒・
//! トライアルスポナー・保管庫・カエルの卵・スニッファーの卵・ミツバチの巣、
//! 村人の POI（ベッドの頭の側・鐘・仕事場のブロック。vlife.rs・villager.rs）。
//!
//! 軽さの決まり: 毎 tick ワールドを探さない。
//! - 初めて近くになったチャンクは palette に入っているかを見て（chunk_has_any）、入っていればそのサブチャンクだけ全部見る（find_blocks）。
//! - 置かれた・壊れた・状態が変わったは world/watch.rs の vib_* で知る（目印のブロックだけはいつでもためる）。

use crate::game::session::Shared;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Sensor,
    Calibrated,
    Shrieker,
    Catalyst,
    Spawner,
    /// モンスタースポナー（mob_spawner。spawner.rs）
    MobSpawner,
    Vault,
    FrogSpawn,
    SnifferEgg,
    Hive,
    /// ベッド（頭の側だけ）
    Bed,
    Bell,
    /// 仕事場のブロック（職業 = Variant）
    Job(i32),
    /// カメの卵（ゾンビの仲間が踏みに行く。ひびが進んで孵るのは ticking/plants.rs）
    TurtleEgg,
    /// ジュークボックス（オウムが踊る。tame.rs）
    Jukebox,
    /// 焚き火（食べ物を焼く。campfire.rs）
    Campfire,
    /// クリーキングの心臓（heart.rs）
    Heart,
}

impl Kind {
    fn of(name: &str) -> Option<Kind> {
        Some(match name.trim_start_matches("minecraft:") {
            "sculk_sensor" => Kind::Sensor,
            "calibrated_sculk_sensor" => Kind::Calibrated,
            "sculk_shrieker" => Kind::Shrieker,
            "sculk_catalyst" => Kind::Catalyst,
            "trial_spawner" => Kind::Spawner,
            "mob_spawner" => Kind::MobSpawner,
            "vault" => Kind::Vault,
            "frog_spawn" => Kind::FrogSpawn,
            "sniffer_egg" => Kind::SnifferEgg,
            "turtle_egg" => Kind::TurtleEgg,
            "bee_nest" | "beehive" => Kind::Hive,
            "bell" => Kind::Bell,
            "jukebox" => Kind::Jukebox,
            "campfire" | "soul_campfire" => Kind::Campfire,
            "creaking_heart" => Kind::Heart,
            n => Kind::Job(super::villager::job_of_block(n)?),
        })
    }
}

pub type P = [i32; 3];

#[derive(Default)]
pub struct Spots {
    /// (次元, 位置) → 種類
    pub at: HashMap<(i32, P), Kind>,
    /// 調べ終わったチャンク（次元, x, z）
    scanned: HashSet<(i32, i32, i32)>,
    kinds: HashMap<u32, Kind>,
    want: HashSet<u32>,
}

impl Spots {
    fn init(&mut self, shared: &Shared) {
        if !self.kinds.is_empty() {
            return;
        }
        for b in &shared.blocks.states {
            if let Some(k) = Kind::of(&b.name) {
                self.kinds.insert(b.network_hash, k);
            }
            // ベッドは頭の側だけを 1 つの POI に
            if b.name == "minecraft:bed" && crate::game::blocks::state::get_b(&shared.blocks, b.network_hash, "head_piece_bit") {
                self.kinds.insert(b.network_hash, Kind::Bed);
            }
        }
        self.want = self.kinds.keys().copied().collect();
        crate::world::watch::vib_track(self.want.clone());
    }

    /// 試験用: そのチャンクを調べ終わったことにする
    #[cfg(test)]
    pub fn mark_scanned(&mut self, dim: i32, cx: i32, cz: i32) {
        self.scanned.insert((dim, cx, cz));
    }

    pub fn kind_of(&self, rid: u32) -> Option<Kind> {
        self.kinds.get(&rid).copied()
    }

    /// 1 秒に 1 回: 人の近く（r チャンク）を調べ、離れたチャンクを忘れる。
    pub fn scan(&mut self, shared: &Shared, chunks: &[(i32, i32, i32)], r: i32) {
        self.init(shared);
        let mut keep = HashSet::new();
        for &(d, px, pz) in chunks {
            for cx in px - r - 2..=px + r + 2 {
                for cz in pz - r - 2..=pz + r + 2 {
                    keep.insert((d, cx, cz));
                }
            }
        }
        self.scanned.retain(|c| keep.contains(c));
        let scanned = &self.scanned;
        self.at.retain(|(d, p), _| scanned.contains(&(*d, p[0] >> 4, p[2] >> 4)));
        let mut found = vec![];
        for &(d, px, pz) in chunks {
            let Some(w) = shared.world_in(d) else { continue };
            for cx in px - r..=px + r {
                for cz in pz - r..=pz + r {
                    if self.scanned.contains(&(d, cx, cz)) {
                        continue;
                    }
                    // まだ無い（地形生成の途中）チャンクは、できてから調べる（先に調べ済みにすると、生成された要塞のスポナーなどを見落とす）
                    if !w.has_chunk(crate::world::bedrock::ChunkPos { x: cx, z: cz, dim: d }, &shared.blocks, shared.fallback_block) {
                        continue;
                    }
                    self.scanned.insert((d, cx, cz));
                    if !w.chunk_has_any(cx, cz, &self.want, &shared.blocks, shared.fallback_block) {
                        continue;
                    }
                    found.clear();
                    w.find_blocks(cx, cz, &self.want, &mut found, &shared.blocks, shared.fallback_block);
                    for &(p, rid) in &found {
                        if let Some(k) = self.kind_of(rid) {
                            self.at.insert((d, p), k);
                        }
                    }
                }
            }
        }
    }

    /// ブロックが変わった（watch の vib_take から）
    pub fn changed(&mut self, dim: i32, p: P, new: u32) {
        if !self.scanned.contains(&(dim, p[0] >> 4, p[2] >> 4)) {
            return;
        }
        match self.kind_of(new) {
            Some(k) => {
                self.at.insert((dim, p), k);
            }
            None => {
                self.at.remove(&(dim, p));
            }
        }
    }

    /// その種類で、c から r 以内のもの
    pub fn near(&self, dim: i32, c: [f32; 3], r: f32, kinds: &[Kind]) -> Vec<(P, Kind)> {
        self.at
            .iter()
            .filter(|((d, p), k)| *d == dim && kinds.contains(k) && dist2(*p, c) <= r * r)
            .map(|((_, p), k)| (*p, *k))
            .collect()
    }

    /// 条件に合う種類で、c から水平 r・高さ dy 以内のもの
    pub fn near_f(&self, dim: i32, c: [f32; 3], r: f32, dy: f32, f: impl Fn(Kind) -> bool) -> Vec<(P, Kind)> {
        self.at
            .iter()
            .filter(|((d, p), k)| *d == dim && f(**k) && (p[0] as f32 + 0.5 - c[0]).powi(2) + (p[2] as f32 + 0.5 - c[2]).powi(2) <= r * r && (p[1] as f32 - c[1]).abs() <= dy)
            .map(|((_, p), k)| (*p, *k))
            .collect()
    }

    /// その種類の全部（次元と位置）
    pub fn all(&self, kind: Kind) -> Vec<(i32, P)> {
        self.at.iter().filter(|(_, k)| **k == kind).map(|(at, _)| *at).collect()
    }

    /// その場所の種類。チャンクをまだ調べていなければ None（分からない）
    pub fn known(&self, dim: i32, p: P) -> Option<Option<Kind>> {
        if !self.scanned.contains(&(dim, p[0] >> 4, p[2] >> 4)) {
            return None;
        }
        Some(self.at.get(&(dim, p)).copied())
    }

    pub fn any(&self, kinds: &[Kind]) -> bool {
        self.at.values().any(|k| kinds.contains(k))
    }
}

/// ブロックの真ん中から c までの距離の 2 乗
pub fn dist2(p: P, c: [f32; 3]) -> f32 {
    (0..3).map(|i| (p[i] as f32 + 0.5 - c[i]).powi(2)).sum()
}
