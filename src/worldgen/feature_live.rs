//! 生きているワールドのブロックの上で、地物を 1 つ置く（12/8）
//!
//! - 骨粉: 草ブロック（GrassBlock.performBonemeal の 128 回）・菌糸ブロック（nylium_bonemeal）・苔（moss_patch_bonemeal）・
//!   キノコ（huge_red/brown_mushroom）・菌（crimson/warped_fungus_planted）。呼ぶ名前は worldgen.json.gz の "bonemeal"。
//! - ボーナスチェスト（BonusChestFeature）: 出現地点のチャンクに 1 つ。
//! - 木（configured の tree・fallen_tree を名前で。ScriptAPI の placeFeature 用）。
//!
//! 呼ぶ側がブロックを読む口（統合版のハッシュ → 生成のブロック番号はサーバー側で引く）を渡し、変わったブロックを受け取る。
//! 読むのは pos のまわり（横 r・縦 below..above）だけで、それより外は岩盤（置き換えられない）として扱う。
use super::*;

/// 骨粉などが名前で呼ぶ地物（placed の番号）と、草ブロックの骨粉でバイオームごとに選ぶ花
pub(super) struct LiveTable {
    by_name: HashMap<String, usize>,
    /// バイオーム番号 → 花の地物（placed の番号）
    flowers: Vec<Vec<usize>>,
    short_grass: u16,
    tall_grass: u16,
    chest: u16,
    torch: u16,
    bedrock: u16,
}

impl LiveTable {
    pub(super) fn read(p: &mut Parser, data: &Value, dim: &Dimension) -> Self {
        let mut by_name = HashMap::new();
        // configured をそのまま置く（Java の Feature.place。flower_default などは同じ名前の placed もあるので placed_ref は使わない）
        let conf_only = |p: &mut Parser, n: &str| -> usize {
            let c = p.conf_ref(&Value::String(n.to_string()));
            p.placed.push(Placed { conf: c, mods: vec![] });
            p.placed.len() - 1
        };
        let bm = &data["bonemeal"];
        for n in bm["features"].as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
            if p.data["configured_feature"][n].is_null() && p.data["placed_feature"][n].is_null() {
                continue;
            }
            // grass_bonemeal だけは placed（VegetationPlacements.GRASS_BONEMEAL）
            let i = if n == "minecraft:grass_bonemeal" { p.placed_ref(&Value::String(n.to_string())) } else { conf_only(p, n) };
            by_name.insert(n.to_string(), i);
        }
        // 木（type が tree・fallen_tree の configured）も名前で置けるようにする（ScriptAPI の Dimension.placeFeature 用。12/8 sapi1 の頼み）
        let trees: Vec<String> = p.data["configured_feature"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(_, v)| {
                        let t = v["type"].as_str().unwrap_or("");
                        t == "minecraft:tree" || t == "minecraft:fallen_tree"
                    })
                    .map(|(k, _)| k.clone())
                    // birch_tall は木を選ぶ random_selector（統合版の名前から呼ばれる）
                    .chain(["minecraft:birch_tall".to_string()].into_iter().filter(|n| m.contains_key(n)))
                    .collect()
            })
            .unwrap_or_default();
        for n in trees {
            if !by_name.contains_key(&n) {
                let i = conf_only(p, &n);
                by_name.insert(n, i);
            }
        }
        // 統合版の地物のうち、Java と同じ処理のもの（晶洞・化石・苔などの広がり・発光地衣類・スカルク・水中のマグマ）も名前で置く
        // （ScriptAPI の placeFeature。統合版の名前 → この名前は script/host/feature1.rs の java_other。12/8）
        for n in [
            "minecraft:amethyst_geode",
            "minecraft:fossil_diamonds",
            "minecraft:fossil_coal",
            "minecraft:moss_patch",
            "minecraft:moss_patch_ceiling",
            "minecraft:clay_with_dripleaves",
            "minecraft:clay_pool_with_dripleaves",
            "minecraft:pale_moss_patch",
            "minecraft:glow_lichen",
            "minecraft:sculk_vein",
            "minecraft:sculk_patch_deep_dark",
            "minecraft:sculk_patch_ancient_city",
            "minecraft:underwater_magma",
        ] {
            if !by_name.contains_key(n) && !p.data["configured_feature"][n].is_null() {
                let i = conf_only(p, n);
                by_name.insert(n.to_string(), i);
            }
        }
        let flowers = dim
            .biomes
            .names
            .iter()
            .map(|b| {
                let key = if b.contains(':') { b.clone() } else { format!("minecraft:{b}") };
                bm["flowers"][&key].as_array().into_iter().flatten().filter_map(|v| v.as_str()).filter_map(|n| by_name.get(n).copied()).collect()
            })
            .collect();
        let reg = &mut *p.reg;
        LiveTable {
            by_name,
            flowers,
            short_grass: reg.id("short_grass", &[]),
            tall_grass: reg.id("tall_grass", &[("half", "lower")]),
            chest: reg.id("chest", &[("facing", "north"), ("type", "single"), ("waterlogged", "false")]),
            torch: reg.id("torch", &[]),
            bedrock: reg.id("bedrock", &[]),
        }
    }
}

/// 置いた結果
pub struct Live {
    /// 変わったブロック（位置, 生成のブロック番号）
    pub set: Vec<([i32; 3], u16)>,
    /// 箱の中身（ボーナスチェスト）
    pub bes: Vec<([i32; 3], super::super::structure::Be)>,
}

impl Features {
    /// 生成のブロック番号の、読めないときの代わり（岩盤）
    pub fn live_unknown(&self) -> u16 {
        self.live.bedrock
    }

    /// 骨粉などで地物を 1 つ置く。
    /// - kind: "grass"（草ブロックの骨粉。pos は草ブロック）か、"bonemeal" の表の名前（pos に置く）
    /// - biome: pos のバイオーム番号（花を選ぶのと、地物のバイオームの読み出しに使う。まわりも同じとみなす）
    /// - span: (横の半径, 下, 上)。読むのは pos のまわりのその範囲と、whole_chunk なら pos のチャンク全体とまわり 1 列（ボーナスチェスト）
    /// - read: (x, y, z) の生成のブロック番号。読めなければ None（岩盤として扱う）
    pub fn place_live(&self, ow: &Overworld, kind: &str, pos: [i32; 3], biome: u16, seed: i64, span: (i32, i32, i32), whole_chunk: bool, read: &mut dyn FnMut(i32, i32, i32) -> Option<u16>) -> Option<Live> {
        let pf = if kind == "grass" { None } else { Some(*self.live.by_name.get(kind)?) };
        let (cx, cz) = (pos[0] >> 4, pos[2] >> 4);
        let (rad, below, above) = span;
        let min_y = (pos[1] - below).max(self.min_y);
        let top = (pos[1] + above).min(self.min_y + self.height);
        if top <= min_y {
            return None;
        }
        let h = (top - min_y) as usize;
        let (ox, oz) = ((cx - 1) * 16, (cz - 1) * 16);
        let unknown = self.live.bedrock;
        let mut blocks: Vec<Vec<u16>> = vec![vec![unknown; 256 * h]; 9];
        // 読んだ柱（ここで変わったものだけを返す）
        let mut read_col = vec![false; 9 * 256];
        for s in 0..9usize {
            for c in 0..256usize {
                let x = ox + (s as i32 / 3) * 16 + (c / 16) as i32;
                let z = oz + (s as i32 % 3) * 16 + (c % 16) as i32;
                let near = (x - pos[0]).abs() <= rad && (z - pos[2]).abs() <= rad;
                // チャンク全体はまわり 1 列も（宝箱の横のたいまつ）
                let in_chunk = (cx * 16 - 1..=cx * 16 + 16).contains(&x) && (cz * 16 - 1..=cz * 16 + 16).contains(&z);
                if !(near || (whole_chunk && in_chunk)) {
                    continue;
                }
                read_col[s * 256 + c] = true;
                for i in 0..h {
                    if let Some(b) = read(x, min_y + i as i32, z) {
                        blocks[s][c * h + i] = b;
                    }
                }
            }
        }
        let ny = (self.height / 4) as usize;
        let protos: Vec<Arc<Proto>> = (0..9)
            .map(|s| Arc::new(Proto { cx: cx - 1 + s / 3, cz: cz - 1 + s % 3, min_y: self.min_y, height: self.height, blocks: vec![], biomes: vec![biome; 256 * ny], surface_h: [top as i16; 256], qbiomes: vec![], zoom_seed: 0 }))
            .collect();
        let before = blocks.clone();
        let mut w = Region { ox, oz, n: 3, center: 4, min_y, h: h as i32, tops: super::fresh_tops(blocks.len()), blocks, protos: &protos, f: self, ow, track: None, bes: vec![], far: Default::default(), fetch: None, ents: vec![] };
        let mut r = Wg::from_seed(seed);
        let (x, y, z) = (pos[0], pos[1], pos[2]);
        match pf {
            Some(pf) => {
                self.place(&mut w, &mut r, pf, pf, (x, y, z), 0);
            }
            None => self.grass_bonemeal(&mut w, &mut r, (x, y, z), biome),
        }
        let mut set = vec![];
        for s in 0..9usize {
            for c in 0..256usize {
                if !read_col[s * 256 + c] {
                    continue;
                }
                let x = ox + (s as i32 / 3) * 16 + (c / 16) as i32;
                let z = oz + (s as i32 % 3) * 16 + (c % 16) as i32;
                for i in 0..h {
                    let (a, b) = (before[s][c * h + i], w.blocks[s][c * h + i]);
                    if a != b {
                        set.push(([x, min_y + i as i32, z], b));
                    }
                }
            }
        }
        Some(Live { set, bes: std::mem::take(&mut w.bes) })
    }

    /// GrassBlock.performBonemeal（26.3）。上の草（grass_bonemeal）か、バイオームの花。
    /// Java は 128 回だが、統合版は 64 回（BDS 1.26.70.3 12/22・平らな草 27 回: 1 回に平均 14.8 本・届くのは 3 マスまで。
    /// 距離 0/1/2/3 ごとに 1.0/7.4/5.5/0.9 本で、64 回の計算 1.0/7.3/5.3/1.1 と合う。128 回だと 23 本で 5 マス先まで届く）
    fn grass_bonemeal(&self, w: &mut Region, r: &mut Wg, (x, y, z): (i32, i32, i32), biome: u16) {
        let t = &self.live;
        let cl = &self.cls;
        let between = |r: &mut Wg| r.next_int_bound(3) - 1;
        'attempt: for attempt in 0..64 {
            let (mut px, mut py, mut pz) = (x, y + 1, z);
            for _ in 0..attempt / 16 {
                let dx = between(r);
                let dy = between(r) * r.next_int_bound(3) / 2;
                let dz = between(r);
                px += dx;
                py += dy;
                pz += dz;
                // stopBonemealSpread: 下が草ブロックでない・その位置が丸ごとのブロック
                let below = w.get(px, py - 1, pz);
                if w.ow.reg.name(below) != "minecraft:grass_block" || cl.sturdy[w.get(px, py, pz) as usize] {
                    continue 'attempt;
                }
            }
            let here = w.get(px, py, pz);
            // 背の低い草に当たったら 1 割で背の高い草（TallGrassBlock.performBonemeal）
            if here == t.short_grass && r.next_float() < 0.1 {
                if cl.air[w.get(px, py + 1, pz) as usize] {
                    if let Some(up) = cl.upper[t.tall_grass as usize] {
                        w.set(px, py, pz, t.tall_grass);
                        w.set(px, py + 1, pz, up);
                    }
                }
            }
            if cl.air[here as usize] && py >= self.min_y && py < self.min_y + self.height {
                if r.next_float() < 0.125 {
                    let list = self.live.flowers.get(biome as usize).map(|v| v.as_slice()).unwrap_or(&[]);
                    if list.is_empty() {
                        return;
                    }
                    let f = list[r.next_int_bound(list.len() as i32) as usize];
                    self.place(w, r, f, f, (px, py, pz), 0);
                } else if let Some(&g) = self.live.by_name.get("minecraft:grass_bonemeal") {
                    self.place(w, r, g, g, (px, py, pz), 0);
                }
            }
        }
    }

    /// BonusChestFeature.place: チャンクの x・z を混ぜた順に見て、MOTION_BLOCKING_NO_LEAVES の高さが空か当たり判定なしなら
    /// 宝箱（spawn_bonus_chest）と、まわり 4 方向の置ける所にたいまつ
    pub(super) fn bonus_chest(&self, w: &mut Region, r: &mut Wg, x: i32, z: i32) -> bool {
        let (x0, z0) = (x.div_euclid(16) * 16, z.div_euclid(16) * 16);
        let mut xs: Vec<i32> = (x0..x0 + 16).collect();
        shuffle(&mut xs, r);
        let mut zs: Vec<i32> = (z0..z0 + 16).collect();
        shuffle(&mut zs, r);
        let cl = &self.cls;
        let t = &self.live;
        for &cx in &xs {
            for &cz in &zs {
                let cy = w.height(&Hm::MotionNoLeaves, cx, cz);
                let b = w.get(cx, cy, cz);
                if cl.air[b as usize] || !cl.motion[b as usize] {
                    w.set(cx, cy, cz, t.chest);
                    let seed = r.next_long();
                    super::super::structure::Level::add_be(w, [cx, cy, cz], super::super::structure::Be::Chest { loot: "loot_tables/chests/spawn_bonus_chest.json", seed });
                    for (dx, dz) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                        let (tx, tz) = (cx + dx, cz + dz);
                        if cl.sturdy[w.get(tx, cy - 1, tz) as usize] {
                            w.set(tx, cy, tz, t.torch);
                        }
                    }
                    return true;
                }
            }
        }
        false
    }
}
