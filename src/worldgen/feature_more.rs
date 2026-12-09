//! 地物の残り（Java 26.3 のクラスに沿って書いたもの。12/8）
//!
//! - spike（氷樹）・block_blob（森の岩）・iceberg（氷山）・blue_ice・underwater_magma・bamboo・huge_red/brown_mushroom
//! - fallen_tree（倒木）・root_system（ツツジの根・硫黄の泉）・coral_tree・coral_claw（サンゴ）・template（砂漠の井戸・硫黄の泉の型）
//! - void_start_platform（虚空の世界の足場）
//!
//! 設定は 26.3 の書き方（tools/worldgen-data.py の FEAT_26 で 26.3 から取る）。
use super::*;

/// 東西南北（Direction.Plane.HORIZONTAL の順: 北 東 南 西）
const HORIZ: [(i32, i32, i32); 4] = [(0, 0, -1), (1, 0, 0), (0, 0, 1), (-1, 0, 0)];

pub(super) struct Crevasse {
    max_width: i32,
    max_length: i32,
    min_footprint: i32,
    cursor_range: i32,
    column_range: i32,
    twist: f32,
    taper: f32,
    turn: f32,
    carve_depth: IntP,
    fill_depth: IntP,
    surface: StateP,
    fill: StateP,
    carvable: Pred,
    barrier: Pred,
}

/// 割れ目の柱 1 本（地表の高さ・元のブロック・掘る深さ）
#[derive(Clone, Copy)]
struct CrevCol {
    y: i32,
    block: u16,
    depth: i32,
}

pub(super) enum More {
    /// CrevasseFeature（26.4。氷の洞窟の割れ目）
    Crevasse(Box<Crevasse>),
    /// SpikeFeature（氷樹）
    Spike { state: u16, on: Pred, rep: Pred },
    /// BlockBlobFeature（森の岩）
    Blob { state: u16, on: Pred },
    /// IcebergFeature（主のブロック・海面）
    Iceberg { state: u16, sea: i32, ids: [u16; 4] },
    /// BlueIceFeature（海面・[青氷, 氷塊, 氷]）
    BlueIce { sea: i32, ids: [u16; 3] },
    /// UnderwaterMagmaFeature
    Magma { search: i32, radius: i32, prob: f32, magma: u16 },
    /// BambooFeature（ポドゾルの割合・[竹（葉なし）, 先（大）, 先の下（大）, 先の下（小）, ポドゾル]・植えられる・ポドゾルにできる）
    Bamboo { prob: f32, ids: [u16; 5], on: usize, podzol_rep: usize },
    /// Huge{Red,Brown}MushroomFeature。cap は [上 西 東 北 南] の 5 ビットで引く
    Mushroom { red: bool, cap: Vec<u16>, stem: u16, radius: i32, on: Pred, rep: usize },
    Fallen(Box<Fallen>),
    Root(Box<Root>),
    CoralTree(usize),
    CoralClaw(usize),
    /// TemplateFeature（型と重み・砂漠の井戸の怪しい砂の宝の表）
    Template { list: Vec<(Tpl, i32)>, total: i32, loot: Option<&'static str>, sus: u16 },
    VoidStart { stone: u16, cobble: u16 },
}

pub(super) enum LogDeco {
    /// attached_to_logs（確率・向き・置くもの）
    Attached(f32, Vec<(i32, i32, i32)>, StateP),
    /// ほかの木の飾り（shelf_mushroom など）
    Tree(Deco),
}

pub(super) struct Fallen {
    trunk: StateP,
    /// 横にした丸太（[x 向き, z 向き]）。trunk が S のときだけ
    side: Option<[u16; 2]>,
    len: IntP,
    stump_vine: bool,
    /// attached_to_logs（確率・向き・置くもの）
    log_deco: Vec<LogDeco>,
}

pub(super) struct Root {
    tree: usize,
    allowed: Pred,
    water_for_tree: i32,
    space: i32,
    level_dist: i32,
    level_dev: i32,
    max_h: i32,
    root_rep: usize,
    root_state: StateP,
    root_tries: i32,
    root_r: i32,
    hang_state: StateP,
    hang_tries: i32,
    hang_r: i32,
    hang_span: i32,
}

/// Java の HashSet<BlockPos> を回す順（Vec3i.hashCode と HashMap のバケツの順）。入れた順に並べた pts を並べ替える
pub(super) fn java_set_order(pts: &mut [(i32, i32, i32)]) {
    let mut cap = 16usize;
    while pts.len() > cap * 3 / 4 {
        cap *= 2;
    }
    let bucket = |&(x, y, z): &(i32, i32, i32)| {
        let h = (y.wrapping_add(z.wrapping_mul(31))).wrapping_mul(31).wrapping_add(x);
        ((h ^ ((h as u32) >> 16) as i32) as u32 as usize) & (cap - 1)
    };
    pts.sort_by_key(bucket);
}

impl Parser<'_> {
    /// 26.x の木の飾り（pale_moss・creaking_heart・shelf_mushroom）
    pub(super) fn deco_more(&mut self, d: &Value) -> Deco {
        let f = |k: &str| d[k].as_f64().unwrap_or(0.0) as f32;
        match d["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "pale_moss" => Deco::PaleMoss {
                leaves: f("leaves_probability"),
                trunk: f("trunk_probability"),
                ground: f("ground_probability"),
                patch: self.conf_ref(&Value::String("minecraft:pale_moss_patch".into())),
                hang: [self.reg.id("pale_hanging_moss", &[("tip", "false")]), self.reg.id("pale_hanging_moss", &[("tip", "true")])],
            },
            "creaking_heart" => Deco::CreakingHeart(f("probability"), self.reg.id("creaking_heart", &[("axis", "y"), ("creaking_heart_state", "dormant"), ("natural", "true")])),
            _ => {
                let ids = ["0", "1"].map(|a| ["north", "east", "south", "west"].map(|fc| self.reg.id("shelf_mushroom", &[("age", a), ("facing", fc)])));
                Deco::ShelfMushroom(f("probability"), ids, self.tag_set("replaceable"))
            }
        }
    }

    /// 26.3 の地物（このファイルのもの）。当てはまらなければ None
    pub(super) fn conf_more(&mut self, ty: &str, c: &Value) -> Option<Conf> {
        let id = |p: &mut Self, n: &str| p.reg.id(n, &[]);
        let m = match ty {
            "spike" => More::Spike { state: self.reg.from_json(&c["state"]), on: self.pred(&c["can_place_on"]), rep: self.pred(&c["can_replace"]) },
            "block_blob" => More::Blob { state: self.reg.from_json(&c["state"]), on: self.pred(&c["can_place_on"]) },
            "iceberg" => More::Iceberg {
                state: self.reg.from_json(&c["state"]),
                sea: self.sea_level,
                ids: [id(self, "snow_block"), id(self, "packed_ice"), id(self, "blue_ice"), self.reg.id("snow", &[("layers", "1")])],
            },
            "blue_ice" => More::BlueIce { sea: self.sea_level, ids: [id(self, "blue_ice"), id(self, "packed_ice"), id(self, "ice")] },
            "underwater_magma" => More::Magma {
                search: c["floor_search_range"].as_i64().unwrap_or(5) as i32,
                radius: c["placement_radius_around_floor"].as_i64().unwrap_or(1) as i32,
                prob: c["placement_probability_per_valid_position"].as_f64().unwrap_or(0.5) as f32,
                magma: id(self, "magma_block"),
            },
            "bamboo" => {
                let st = |p: &mut Self, leaves: &str, stage: &str| p.reg.id("bamboo", &[("age", "1"), ("leaves", leaves), ("stage", stage)]);
                More::Bamboo {
                    prob: c["probability"].as_f64().unwrap_or(0.0) as f32,
                    ids: [st(self, "none", "0"), st(self, "large", "1"), st(self, "large", "0"), st(self, "small", "0"), self.reg.id("podzol", &[("snowy", "false")])],
                    on: self.tag_set("bamboo_plantable_on"),
                    podzol_rep: self.tag_set("beneath_bamboo_podzol_replaceable"),
                }
            }
            "huge_red_mushroom" | "huge_brown_mushroom" => {
                let red = ty == "huge_red_mushroom";
                let base = self.reg.from_json(&c["cap_provider"]);
                let cap = (0..32u32)
                    .map(|bits| {
                        let mut s = base;
                        for (i, k) in ["up", "west", "east", "north", "south"].iter().enumerate() {
                            if i == 0 && !red {
                                continue;
                            }
                            s = self.reg.with(s, k, if bits >> i & 1 == 1 { "true" } else { "false" });
                        }
                        s
                    })
                    .collect();
                More::Mushroom {
                    red,
                    cap,
                    stem: self.reg.from_json(&c["stem_provider"]),
                    radius: c["foliage_radius"].as_i64().unwrap_or(2) as i32,
                    on: self.pred(&c["can_place_on"]),
                    rep: self.tag_set("replaceable_by_mushrooms"),
                }
            }
            "fallen_tree" => {
                let trunk = self.state(&c["trunk_provider"]);
                let side = if let StateP::S(s) = trunk { Some([self.reg.with(s, "axis", "x"), self.reg.with(s, "axis", "z")]) } else { None };
                let has = |k: &str, t: &str| c[k].as_array().is_some_and(|a| a.iter().any(|d| d["type"].as_str().unwrap_or("").ends_with(t)));
                let mut log_deco = vec![];
                for d in c["log_decorators"].as_array().into_iter().flatten() {
                    let t = d["type"].as_str().unwrap_or("").trim_start_matches("minecraft:");
                    if t == "attached_to_logs" {
                        let dirs = d["directions"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(dir_of).collect()).unwrap_or_default();
                        log_deco.push(LogDeco::Attached(d["probability"].as_f64().unwrap_or(0.0) as f32, dirs, self.state(&d["block_provider"])));
                    } else if matches!(t, "pale_moss" | "creaking_heart" | "shelf_mushroom") {
                        log_deco.push(LogDeco::Tree(self.deco_more(d)));
                    }
                }
                More::Fallen(Box::new(Fallen { trunk, side, len: IntP::parse(&c["log_length"]), stump_vine: has("stump_decorators", "trunk_vine"), log_deco }))
            }
            "root_system" => {
                let i = |k: &str, d: i64| c[k].as_i64().unwrap_or(d) as i32;
                let rep = c["root_replaceable"].as_str().unwrap_or("").trim_start_matches('#').to_string();
                More::Root(Box::new(Root {
                    tree: self.placed_obj(&c["feature"]),
                    allowed: self.pred(&c["allowed_tree_position"]),
                    water_for_tree: i("allowed_vertical_water_for_tree", 2),
                    space: i("required_vertical_space_for_tree", 1),
                    level_dist: i("level_test_distance", 0),
                    level_dev: i("max_level_deviation", 0),
                    max_h: i("root_column_max_height", 1),
                    root_rep: self.tag_set(&rep),
                    root_state: self.state(&c["root_state_provider"]),
                    root_tries: i("root_placement_attempts", 1),
                    root_r: i("root_radius", 1),
                    hang_state: self.state(&c["hanging_root_state_provider"]),
                    hang_tries: i("hanging_root_placement_attempts", 1),
                    hang_r: i("hanging_root_radius", 1),
                    hang_span: i("hanging_roots_vertical_span", 1),
                }))
            }
            "coral_tree" => More::CoralTree(self.placed_obj(&c["feature"])),
            "coral_claw" => More::CoralClaw(self.placed_obj(&c["feature"])),
            "template" => {
                let mut list = vec![];
                for e in c["templates"].as_array().into_iter().flatten() {
                    let name = e["data"]["id"].as_str().unwrap_or("");
                    if let Some(t) = self.tpl(name) {
                        list.push((t, e["weight"].as_i64().unwrap_or(1) as i32));
                    }
                }
                let total = list.iter().map(|x| x.1).sum();
                // 怪しい砂の宝の表（rule の append_loot。統合版の表の名前へ）
                let txt = c["processors"].to_string();
                let loot = txt.contains("archaeology/desert_well").then_some("loot_tables/entities/desert_well_brushable_block.json");
                More::Template { list, total, loot, sus: id(self, "suspicious_sand") }
            }
            "void_start_platform" => More::VoidStart { stone: id(self, "stone"), cobble: id(self, "cobblestone") },
            "speleothem" => {
                let d = self.drip_of(c);
                let f = |k: &str, v: f64| c[k].as_f64().unwrap_or(v) as f32;
                return Some(Conf::Pointed {
                    d,
                    taller: f("chance_of_taller_generation", 0.2),
                    spread: f("chance_of_directional_spread", 0.7),
                    r2: f("chance_of_spread_radius2", 0.5),
                    r3: f("chance_of_spread_radius3", 0.5),
                });
            }
            "speleothem_cluster" => {
                let d = self.drip_of(c);
                return Some(Conf::DripCluster(Box::new(DripCluster {
                    d,
                    range: c["floor_to_ceiling_search_range"].as_i64().unwrap_or(12) as i32,
                    height: IntP::parse(&c["height"]),
                    radius: IntP::parse(&c["radius"]),
                    max_diff: c["max_stalagmite_stalactite_height_diff"].as_i64().unwrap_or(1) as i32,
                    dev: c["height_deviation"].as_i64().unwrap_or(3) as i32,
                    thick: IntP::parse(&c["speleothem_block_layer_thickness"]),
                    density: FloatP::parse(&c["density"]),
                    wetness: FloatP::parse(&c["wetness"]),
                    chance_max: c["chance_of_speleothem_at_max_distance_from_center"].as_f64().unwrap_or(0.1) as f32,
                    edge_max: c["max_distance_from_edge_affecting_chance_of_speleothem"].as_i64().unwrap_or(3) as i32,
                    center_max: c["max_distance_from_center_affecting_height_bias"].as_i64().unwrap_or(8) as i32,
                    mode: match c["placement_options"]["placement_mode"].as_str() {
                        Some("floor_only") => 1,
                        Some("ceiling_only") => 2,
                        _ => 0,
                    },
                    water: c["placement_options"]["allow_water_placement"].as_bool().unwrap_or(true),
                })));
            }
            // 26.4: large_dripstone が large_speleothem に（base_block・replaceable_blocks を持つ。大きなつらら）
            "large_speleothem" => {
                let d = self.drip_of(c);
                let cr = &c["column_radius"];
                return Some(Conf::LargeDrip(Box::new(LargeDrip {
                    d,
                    range: c["floor_to_ceiling_search_range"].as_i64().unwrap_or(30) as i32,
                    rmin: cr["min_inclusive"].as_i64().unwrap_or(3) as i32,
                    rmax: cr["max_inclusive"].as_i64().unwrap_or(19) as i32,
                    scale: FloatP::parse(&c["height_scale"]),
                    ratio: c["max_column_radius_to_cave_height_ratio"].as_f64().unwrap_or(0.33) as f32,
                    blunt_down: FloatP::parse(&c["stalactite_bluntness"]),
                    blunt_up: FloatP::parse(&c["stalagmite_bluntness"]),
                    wind: FloatP::parse(&c["wind_speed"]),
                    wind_r: c["min_radius_for_wind"].as_i64().unwrap_or(4) as i32,
                    wind_b: c["min_bluntness_for_wind"].as_f64().unwrap_or(0.6) as f32,
                })));
            }
            // 26.4: CrevasseFeature（氷の洞窟の割れ目。底に水・上にもろい氷）
            "crevasse" => {
                let f = |k: &str| c[k].as_f64().unwrap_or(0.0) as f32;
                let n = |k: &str, d: i64| c[k].as_i64().unwrap_or(d) as i32;
                More::Crevasse(Box::new(Crevasse {
                    max_width: n("max_width", 4),
                    max_length: n("max_length", 16),
                    min_footprint: n("min_footprint", 10),
                    cursor_range: n("cursor_surface_search_range", 8),
                    column_range: n("column_surface_search_range", 8),
                    twist: f("twistiness"),
                    taper: f("tapering"),
                    turn: f("turn_factor"),
                    carve_depth: IntP::parse(&c["carve_depth"]),
                    fill_depth: IntP::parse(&c["fill_depth"]),
                    surface: self.state(&c["surface_block"]),
                    fill: self.state(&c["fill_block"]),
                    carvable: self.pred(&c["carvable_blocks"]),
                    barrier: self.pred(&c["acceptable_barrier"]),
                }))
            }
            _ => return None,
        };
        Some(Conf::More(Box::new(m)))
    }

    /// 26.x の speleothem の base_block・pointed_block・replaceable_blocks
    fn drip_of(&mut self, c: &Value) -> Drip {
        let pointed_name = c["pointed_block"].as_str().unwrap_or("minecraft:pointed_dripstone").to_string();
        let th = ["tip_merge", "tip", "frustum", "middle", "base"];
        let pointed = ["up", "down"].map(|d| th.map(|t| self.reg.id(&pointed_name, &[("vertical_direction", d), ("thickness", t), ("waterlogged", "false")])));
        let block = self.reg.from_json(&c["base_block"]);
        let rep = self.blocks_set(&c["replaceable_blocks"]);
        // 26.4: 根元を attached にする（つらら）
        let att = (c["placement_options"]["base_block_transformer"].as_str() == Some("set_attached")).then(|| pointed.map(|row| row.map(|i| self.reg.with(i, "attached", "true"))));
        Drip { block, pointed, rep, stone: self.tag_set("base_stone_overworld"), att }
    }
}

impl Features {
    /// CrevasseFeature.findCarvableSurface: (x, y, z) の上 range/2 から下へ、上が空気で掘れるブロックを探す
    fn crev_surface(&self, w: &Region, r: &mut Wg, c: &Crevasse, x: i32, y: i32, z: i32, range: i32) -> Option<(i32, u16)> {
        let top = y + range / 2;
        let mut above_empty = self.air_at(w, x, top + 1, z);
        let min = w.min_y.max(top - range);
        let mut cy = top;
        while cy >= min {
            let b = w.get(x, cy, z);
            if above_empty && self.test(w, &c.carvable, x, cy, z, r) {
                return Some((cy, b));
            }
            above_empty = self.cls.air[b as usize];
            cy -= 1;
        }
        None
    }

    /// CrevasseFeature.appendBranchColumns
    #[allow(clippy::too_many_arguments)]
    fn crev_branch(&self, w: &Region, r: &mut Wg, c: &Crevasse, cols: &mut std::collections::BTreeMap<(i32, i32), CrevCol>, origin: (i32, i32, i32), len: i32, carve: i32, mut yaw: f32) {
        let (mut cx, mut cz) = (origin.0 as f64, origin.2 as f64);
        let mut prev_y = origin.1;
        let mut acc = 0.0f32;
        for step in 0..len {
            let dir = r.next_gaussian() as f32;
            let mag = r.next_float();
            acc *= 0.5;
            cx += (yaw as f64).cos();
            let bx = cx.floor() as i32;
            acc += dir * mag * c.twist;
            yaw += acc * c.turn;
            cz += (yaw as f64).sin();
            let bz = cz.floor() as i32;
            let Some((sy, _)) = self.crev_surface(w, r, c, bx, prev_y, bz, c.cursor_range) else { continue };
            let progress = step as f32 / len as f32;
            let taper = 1.0 - progress * c.taper;
            let radius = (c.max_width as f32 * 0.5 * taper).max(0.5);
            let r2 = radius * radius;
            let max_depth = ((carve as f32 * taper) as i32).max(1);
            let er = radius.ceil() as i32;
            for x in bx - er..=bx + er {
                for z in bz - er..=bz + er {
                    let (dx, dz) = (x - bx, z - bz);
                    if (dx * dx + dz * dz) as f32 > r2 || cols.contains_key(&(x, z)) {
                        continue;
                    }
                    let Some((cy, block)) = self.crev_surface(w, r, c, x, sy, z, c.column_range) else { continue };
                    let mut depth = 1;
                    let mut ty = cy - 1;
                    while depth < max_depth && self.test(w, &c.carvable, x, ty, z, r) {
                        ty -= 1;
                        depth += 1;
                    }
                    cols.insert((x, z), CrevCol { y: cy, block, depth: depth - 1 });
                }
            }
            prev_y = sy;
        }
    }

    fn crevasse(&self, w: &mut Region, r: &mut Wg, c: &Crevasse, x: i32, y: i32, z: i32) -> bool {
        use std::collections::BTreeMap;
        const SIDES: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
        let carve = c.carve_depth.sample(r);
        if y <= w.min_y + carve {
            return false;
        }
        let len = c.max_length / 2;
        let yaw = r.next_float() * (std::f32::consts::PI * 2.0);
        let fill_depth = c.fill_depth.sample(r);
        // (x, z) の順（Java は最後に x → z で並べ直してから掘る）
        let mut cols: BTreeMap<(i32, i32), CrevCol> = BTreeMap::new();
        for d in 0..2 {
            self.crev_branch(w, r, c, &mut cols, (x, y, z), len, carve, yaw + d as f32 * std::f32::consts::PI);
        }
        // removeDisconnectedColumns: 始点からつながり、隣との段差が 1 までの柱だけ残す
        let steep = |cols: &BTreeMap<(i32, i32), CrevCol>, (cx, cz): (i32, i32)| {
            let me = cols[&(cx, cz)];
            SIDES.iter().any(|(dx, dz)| cols.get(&(cx + dx, cz + dz)).is_some_and(|n| (me.y - n.y).abs() > 1))
        };
        if !cols.contains_key(&(x, z)) || steep(&cols, (x, z)) {
            return false;
        }
        let mut list = vec![(x, z)];
        let mut seen: std::collections::HashSet<(i32, i32)> = [(x, z)].into();
        let mut i = 0;
        while i < list.len() {
            let (cx, cz) = list[i];
            i += 1;
            for (dx, dz) in SIDES {
                let n = (cx + dx, cz + dz);
                if !cols.contains_key(&n) || seen.contains(&n) || steep(&cols, n) {
                    continue;
                }
                list.push(n);
                seen.insert(n);
            }
        }
        cols.retain(|k, _| seen.contains(k));
        if (cols.len() as i32) < c.min_footprint {
            return false;
        }
        let lowest = cols.values().map(|k| k.y).min().unwrap_or(y);
        let fill_level = (y - fill_depth).min(lowest - 1);
        let keys: Vec<(i32, i32)> = cols.keys().copied().collect();
        for (cx, cz) in keys {
            let col = cols[&(cx, cz)];
            let bottom = col.y - col.depth;
            let mut carved = false;
            let mut cy = col.y;
            while cy >= bottom {
                let fb = self.pick(w, &c.fill, r, cx, cy, cz);
                let fill = fb != NONE && cy <= fill_level;
                if !fill && SIDES.iter().any(|(dx, dz)| self.fluid(w, cx + dx, cy, cz + dz)) {
                    break;
                }
                let put = if fill { fb } else { AIR };
                let put_name = w.ow.reg.name(put).to_string();
                // sealExternalSides: 外の隣が壁でなければ、元の地表のブロックでふさぐ
                for (dx, dz) in SIDES {
                    let (nx, nz) = (cx + dx, cz + dz);
                    if self.test(w, &c.barrier, nx, cy, nz, r) || cols.get(&(nx, nz)).is_some_and(|n| cy >= n.y - n.depth && cy <= n.y) {
                        continue;
                    }
                    let nb = w.get(nx, cy, nz);
                    if (!fill && self.cls.air[nb as usize]) || w.ow.reg.name(nb) == put_name {
                        continue;
                    }
                    w.set(nx, cy, nz, col.block);
                }
                w.set(cx, cy, cz, put);
                if fill && cy == bottom && !self.test(w, &c.barrier, cx, cy - 1, cz, r) && w.ow.reg.name(w.get(cx, cy - 1, cz)) != put_name {
                    w.set(cx, cy - 1, cz, col.block);
                }
                carved = true;
                cy -= 1;
            }
            if carved {
                let sb = self.pick(w, &c.surface, r, cx, col.y, cz);
                if sb != NONE {
                    w.set(cx, col.y, cz, sb);
                }
            }
        }
        true
    }

    fn fluid(&self, w: &Region, x: i32, y: i32, z: i32) -> bool {
        let b = w.get(x, y, z) as usize;
        self.cls.water[b] || self.cls.lava[b]
    }

    fn air_at(&self, w: &Region, x: i32, y: i32, z: i32) -> bool {
        self.cls.air[w.get(x, y, z) as usize]
    }

    pub(super) fn place_more(&self, w: &mut Region, r: &mut Wg, m: &More, top: usize, (x, y, z): (i32, i32, i32), depth: u32) -> bool {
        match m {
            More::Spike { state, on, rep } => self.spike(w, r, *state, on, rep, x, y, z),
            More::Blob { state, on } => {
                let (mut x, mut y, mut z) = (x, y, z);
                while y > w.min_y + 3 && !self.test(w, on, x, y - 1, z, r) {
                    y -= 1;
                }
                if y <= w.min_y + 3 {
                    return false;
                }
                for _ in 0..3 {
                    let xr = r.next_int_bound(2);
                    let yr = r.next_int_bound(2);
                    let zr = r.next_int_bound(2);
                    let tr = (xr + yr + zr) as f32 * 0.333 + 0.5;
                    // betweenClosed: x が速く、次に y、z が外
                    for bz in z - zr..=z + zr {
                        for by in y - yr..=y + yr {
                            for bx in x - xr..=x + xr {
                                let d2 = ((bx - x) * (bx - x) + (by - y) * (by - y) + (bz - z) * (bz - z)) as f64;
                                if d2 <= (tr * tr) as f64 {
                                    w.set(bx, by, bz, *state);
                                }
                            }
                        }
                    }
                    x += -1 + r.next_int_bound(2);
                    y -= r.next_int_bound(2);
                    z += -1 + r.next_int_bound(2);
                }
                true
            }
            More::Iceberg { state, sea, ids } => {
                self.iceberg(w, r, *state, *sea, ids, x, z);
                true
            }
            More::BlueIce { sea, ids } => self.blue_ice(w, r, *sea, ids, x, y, z),
            More::Magma { search, radius, prob, magma } => self.under_magma(w, r, *search, *radius, *prob, *magma, x, y, z),
            More::Bamboo { prob, ids, on, podzol_rep } => {
                if !self.air_at(w, x, y, z) {
                    return false;
                }
                if self.sets[*on].get(w.get(x, y - 1, z) as usize).copied().unwrap_or(false) {
                    let height = r.next_int_bound(12) + 5;
                    if r.next_float() < *prob {
                        let rr = r.next_int_bound(4) + 1;
                        for xx in x - rr..=x + rr {
                            for zz in z - rr..=z + rr {
                                let (xd, zd) = (xx - x, zz - z);
                                if xd * xd + zd * zd <= rr * rr {
                                    let py = w.height(&Hm::WorldSurface, xx, zz) - 1;
                                    if self.is(w, *podzol_rep, xx, py, zz) {
                                        w.set(xx, py, zz, ids[4]);
                                    }
                                }
                            }
                        }
                    }
                    let mut by = y;
                    let mut i = 0;
                    while i < height && self.air_at(w, x, by, z) {
                        w.set(x, by, z, ids[0]);
                        by += 1;
                        i += 1;
                    }
                    if by - y >= 3 {
                        w.set(x, by, z, ids[1]);
                        w.set(x, by - 1, z, ids[2]);
                        w.set(x, by - 2, z, ids[3]);
                    }
                }
                true
            }
            More::Mushroom { red, cap, stem, radius, on, rep } => self.huge_mushroom(w, r, *red, cap, *stem, *radius, on, *rep, x, y, z),
            More::Fallen(f) => {
                self.fallen_tree(w, r, f, x, y, z);
                true
            }
            More::Root(rs) => self.root_system(w, r, rs, top, x, y, z, depth),
            More::CoralTree(pf) => {
                let (mut px, mut py, mut pz) = (x, y, z);
                let trunk = r.next_int_bound(3) + 1;
                for _ in 0..trunk {
                    if !self.place(w, r, *pf, top, (px, py, pz), depth + 1) {
                        return true;
                    }
                    py += 1;
                }
                let topp = (px, py, pz);
                let n = r.next_int_bound(3) + 2;
                let mut dirs = HORIZ.to_vec();
                shuffle(&mut dirs, r);
                for &(dx, _, dz) in dirs.iter().take(n as usize) {
                    (px, py, pz) = (topp.0 + dx, topp.1, topp.2 + dz);
                    let bh = r.next_int_bound(5) + 2;
                    let mut seg = 0;
                    let mut j = 0;
                    while j < bh && self.place(w, r, *pf, top, (px, py, pz), depth + 1) {
                        seg += 1;
                        py += 1;
                        if j == 0 || seg >= 2 && r.next_float() < 0.25 {
                            px += dx;
                            pz += dz;
                            seg = 0;
                        }
                        j += 1;
                    }
                }
                true
            }
            More::CoralClaw(pf) => {
                if !self.place(w, r, *pf, top, (x, y, z), depth + 1) {
                    return false;
                }
                let ci = r.next_int_bound(4) as usize;
                let n = r.next_int_bound(2) + 2;
                // Stream.of(claw, 時計回り, 反時計回り) を混ぜる
                let mut poss = vec![ci, (ci + 1) % 4, (ci + 3) % 4];
                shuffle(&mut poss, r);
                let claw = HORIZ[ci];
                for &bi in poss.iter().take(n as usize) {
                    let b = HORIZ[bi];
                    let (mut px, mut py, mut pz) = (x + b.0, y, z + b.2);
                    let side_len = r.next_int_bound(2) + 1;
                    let (seg, inway) = if bi == ci {
                        (claw, r.next_int_bound(3) + 2)
                    } else {
                        py += 1;
                        let s = if r.next_int_bound(2) == 0 { b } else { (0, 1, 0) };
                        (s, r.next_int_bound(3) + 3)
                    };
                    let mut i = 0;
                    while i < side_len && self.place(w, r, *pf, top, (px, py, pz), depth + 1) {
                        px += seg.0;
                        py += seg.1;
                        pz += seg.2;
                        i += 1;
                    }
                    px -= seg.0;
                    py -= seg.1;
                    pz -= seg.2;
                    py += 1;
                    for _ in 0..inway {
                        px += claw.0;
                        pz += claw.2;
                        if !self.place(w, r, *pf, top, (px, py, pz), depth + 1) {
                            break;
                        }
                        if r.next_float() < 0.25 {
                            py += 1;
                        }
                    }
                }
                true
            }
            More::Template { list, total, loot, sus } => {
                if list.is_empty() || *total <= 0 {
                    return false;
                }
                let mut k = r.next_int_bound(*total);
                let mut t = &list[0].0;
                for (tp, wt) in list {
                    k -= wt;
                    if k < 0 {
                        t = tp;
                        break;
                    }
                }
                let rot = r.next_int_bound(4) as usize;
                // getRotatedOffset: 西・北を回した向き × 大きさの半分
                let (hx, hz) = (t.size[0] / 2, t.size[2] / 2);
                let ox = [(-1, 0), (0, -1), (1, 0), (0, 1)][rot];
                let oz = [(0, -1), (1, 0), (0, 1), (-1, 0)][rot];
                let (bx, bz) = (x + ox.0 * hx + oz.0 * hz, z + ox.1 * hx + oz.1 * hz);
                // getRandomPalette（型の色違いは 1 つでも nextInt を引く）
                let _ = r.next_int_bound(1);
                for b in &t.blocks {
                    let [lx, ly, lz] = b.pos;
                    let (dx, dz) = match rot {
                        1 => (-lz, lx),
                        2 => (-lx, -lz),
                        3 => (lz, -lx),
                        _ => (lx, lz),
                    };
                    let (px, py, pz) = (bx + dx, y + ly, bz + dz);
                    let s = b.ids[rot];
                    w.set(px, py, pz, s);
                    if let Some(l) = loot {
                        if s == *sus {
                            let seed = (px as i64).wrapping_mul(3129871) ^ (pz as i64).wrapping_mul(116129781) ^ py as i64;
                            super::super::structure::Level::add_be(w, [px, py, pz], super::super::structure::Be::Loot { id: "BrushableBlock", loot: l, seed });
                        }
                    }
                }
                true
            }
            More::Crevasse(c) => self.crevasse(w, r, c, x, y, z),
            More::VoidStart { stone, cobble } => {
                let (cx, cz) = (x >> 4, z >> 4);
                if (cx - 0).abs().max((cz - 0).abs()) > 1 {
                    return true;
                }
                let py = y + 3;
                for bz in cz * 16..cz * 16 + 16 {
                    for bx in cx * 16..cx * 16 + 16 {
                        if (8 - bx).abs().max((8 - bz).abs()) <= 16 {
                            w.set(bx, py, bz, if bx == 8 && bz == 8 { *cobble } else { *stone });
                        }
                    }
                }
                true
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spike(&self, w: &mut Region, r: &mut Wg, state: u16, on: &Pred, rep: &Pred, x: i32, y: i32, z: i32) -> bool {
        let mut y = y;
        while self.air_at(w, x, y, z) && y > w.min_y + 2 {
            y -= 1;
        }
        if !self.test(w, on, x, y, z, r) {
            return false;
        }
        y += r.next_int_bound(4);
        let height = r.next_int_bound(4) + 7;
        let width = height / 4 + r.next_int_bound(2);
        if width > 1 && r.next_int_bound(60) == 0 {
            y += 10 + r.next_int_bound(30);
        }
        for yo in 0..height {
            let scale = (1.0 - yo as f32 / height as f32) * width as f32;
            let nw = scale.ceil() as i32;
            for xo in -nw..=nw {
                let dx = xo.abs() as f32 - 0.25;
                for zo in -nw..=nw {
                    let dz = zo.abs() as f32 - 0.25;
                    if (xo == 0 && zo == 0 || dx * dx + dz * dz <= scale * scale) && (xo != -nw && xo != nw && zo != -nw && zo != nw || r.next_float() <= 0.75) {
                        let (px, py, pz) = (x + xo, y + yo, z + zo);
                        if self.air_at(w, px, py, pz) || self.test(w, rep, px, py, pz, r) {
                            w.set(px, py, pz, state);
                        }
                        if yo != 0 && nw > 1 {
                            let ny = y - yo;
                            if self.air_at(w, px, ny, pz) || self.test(w, rep, px, ny, pz, r) {
                                w.set(px, ny, pz, state);
                            }
                        }
                    }
                }
            }
        }
        let pw = (width - 1).clamp(0, 1);
        for xo in -pw..=pw {
            for zo in -pw..=pw {
                let (px, pz) = (x + xo, z + zo);
                let mut cy = y - 1;
                let mut run = 50;
                if xo.abs() == 1 && zo.abs() == 1 {
                    run = r.next_int_bound(5);
                }
                while cy > 50 {
                    let b = w.get(px, cy, pz);
                    if !self.cls.air[b as usize] && !self.test(w, rep, px, cy, pz, r) && b != state {
                        break;
                    }
                    w.set(px, cy, pz, state);
                    cy -= 1;
                    run -= 1;
                    if run <= 0 {
                        cy -= r.next_int_bound(5) + 1;
                        run = r.next_int_bound(5);
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn iceberg(&self, w: &mut Region, r: &mut Wg, main: u16, sea: i32, ids: &[u16; 4], x: i32, z: i32) {
        let [snow_block, packed, blue, _] = *ids;
        let y = sea;
        let snow_top = r.next_double() > 0.7;
        let angle = r.next_double() * 2.0 * std::f64::consts::PI;
        let ea = 11 - r.next_int_bound(5);
        let ec = 3 + r.next_int_bound(3);
        let ellipse = r.next_double() > 0.7;
        let mut over = if ellipse { r.next_int_bound(6) + 6 } else { r.next_int_bound(15) + 3 };
        if !ellipse && r.next_double() > 0.9 {
            over += r.next_int_bound(19) + 7;
        }
        let under = (over + r.next_int_bound(11)).min(18);
        let width = (over + r.next_int_bound(7) - r.next_int_bound(5)).min(11);
        let a = if ellipse { ea } else { 11 };
        let is_berg = |b: u16| b == packed || b == snow_block || b == blue;
        for xo in -a..a {
            for zo in -a..a {
                for yo in 0..over {
                    let radius = if ellipse { Self::rad_ellipse(yo, over, width) } else { Self::rad_round(r, yo, over, width) };
                    if ellipse || xo < radius {
                        self.berg_block(w, r, (x, y, z), over, xo, yo, zo, radius, a, ellipse, ec, angle, snow_top, main, ids);
                    }
                }
            }
        }
        // smooth
        let sa = if ellipse { ea } else { width / 2 };
        for sx in -sa..=sa {
            for sz in -sa..=sa {
                for yo in 0..=over {
                    let (px, py, pz) = (x + sx, y + yo, z + sz);
                    let b = w.get(px, py, pz);
                    if is_berg(b) || w.ow.reg.name(b) == "minecraft:snow" {
                        if self.air_at(w, px, py - 1, pz) {
                            w.set(px, py, pz, AIR);
                            w.set(px, py + 1, pz, AIR);
                        } else if is_berg(b) {
                            let sides = [w.get(px - 1, py, pz), w.get(px + 1, py, pz), w.get(px, py, pz - 1), w.get(px, py, pz + 1)];
                            if sides.iter().filter(|&&s| !is_berg(s)).count() >= 3 {
                                w.set(px, py, pz, AIR);
                            }
                        }
                    }
                }
            }
        }
        for xo in -a..a {
            for zo in -a..a {
                let mut yo = -1;
                while yo > -under {
                    let na = if ellipse { (a as f32 * (1.0 - (yo as f64).powf(2.0) as f32 / (under as f32 * 8.0))).ceil() as i32 } else { a };
                    let radius = Self::rad_steep(r, -yo, under, width);
                    if xo < radius {
                        self.berg_block(w, r, (x, y, z), under, xo, yo, zo, radius, na, ellipse, ec, angle, snow_top, main, ids);
                    }
                    yo -= 1;
                }
            }
        }
        let cut = if ellipse { r.next_double() > 0.1 } else { r.next_double() > 0.7 };
        if cut {
            let sx = if r.next_bool() { -1 } else { 1 };
            let sz = if r.next_bool() { -1 } else { 1 };
            let mut xoff = r.next_int_bound((width / 2 - 2).max(1));
            if r.next_bool() {
                xoff = width / 2 + 1 - r.next_int_bound((width - width / 2 - 1).max(1));
            }
            let mut zoff = r.next_int_bound((width / 2 - 2).max(1));
            if r.next_bool() {
                zoff = width / 2 + 1 - r.next_int_bound((width - width / 2 - 1).max(1));
            }
            if ellipse {
                xoff = r.next_int_bound((ea - 5).max(1));
                zoff = xoff;
            }
            let lo = (sx * xoff, sz * zoff);
            let ang = if ellipse { angle + std::f64::consts::PI / 2.0 } else { r.next_double() * 2.0 * std::f64::consts::PI };
            for yo in 0..over - 3 {
                let radius = Self::rad_round(r, yo, over, width);
                self.berg_carve(w, radius, yo, (x, y, z), false, ang, lo, ea, ec, ids);
            }
            let mut yo = -1;
            while yo > -over + r.next_int_bound(5) {
                let radius = Self::rad_steep(r, -yo, over, width);
                self.berg_carve(w, radius, yo, (x, y, z), true, ang, lo, ea, ec, ids);
                yo -= 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn berg_carve(&self, w: &mut Region, radius: i32, yo: i32, o: (i32, i32, i32), under: bool, angle: f64, lo: (i32, i32), ea: i32, ec: i32, ids: &[u16; 4]) {
        let [snow_block, packed, blue, _] = *ids;
        let a = radius + 1 + ea / 3;
        let c = (radius - 3).min(3) + ec / 2 - 1;
        for xo in -a..a {
            for zo in -a..a {
                if Self::sd_ellipse(xo, zo, lo, a, c, angle) < 0.0 {
                    let (px, py, pz) = (o.0 + xo, o.1 + yo, o.2 + zo);
                    let b = w.get(px, py, pz);
                    if b == packed || b == snow_block || b == blue {
                        if under {
                            w.set(px, py, pz, WATER);
                        } else {
                            w.set(px, py, pz, AIR);
                            if w.ow.reg.name(w.get(px, py + 1, pz)) == "minecraft:snow" {
                                w.set(px, py + 1, pz, AIR);
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn berg_block(&self, w: &mut Region, r: &mut Wg, o: (i32, i32, i32), height: i32, xo: i32, yo: i32, zo: i32, radius: i32, a: i32, ellipse: bool, ec: i32, angle: f64, snow_top: bool, main: u16, ids: &[u16; 4]) {
        let sd = if ellipse {
            let mut c = ec;
            if yo > 0 && height - yo <= 3 {
                c -= 4 - (height - yo);
            }
            Self::sd_ellipse(xo, zo, (0, 0), a, c, angle)
        } else {
            let off = 10.0 * r.next_float().clamp(0.2, 0.8) / radius as f32;
            off as f64 + (xo as f64).powf(2.0) + (zo as f64).powf(2.0) - (radius as f64).powf(2.0)
        };
        if sd < 0.0 {
            let (px, py, pz) = (o.0 + xo, o.1 + yo, o.2 + zo);
            let cmp = if ellipse { -0.5 } else { (-6 - r.next_int_bound(3)) as f64 };
            if sd > cmp && r.next_double() > 0.9 {
                return;
            }
            // setIcebergBlock
            let snow_block = ids[0];
            let b = w.get(px, py, pz);
            let ice = self.cls.ice[b as usize] && self.ow_name_is(w, b, "minecraft:ice");
            if self.cls.air[b as usize] || b == snow_block || ice || self.cls.water[b as usize] {
                let hdiff = height - yo;
                let randomness = !ellipse || r.next_double() > 0.05;
                let div = if ellipse { 3 } else { 2 };
                if snow_top && !self.cls.water[b as usize] && (hdiff as f64) <= (r.next_int_bound((height / div).max(1)) as f64 + height as f64 * 0.6) && randomness {
                    w.set(px, py, pz, snow_block);
                } else {
                    w.set(px, py, pz, main);
                }
            }
        }
    }

    fn ow_name_is(&self, w: &Region, b: u16, n: &str) -> bool {
        w.ow.reg.name(b) == n
    }

    fn sd_ellipse(xo: i32, zo: i32, o: (i32, i32), a: i32, c: i32, angle: f64) -> f64 {
        let (dx, dz) = ((xo - o.0) as f64, (zo - o.1) as f64);
        ((dx * angle.cos() - dz * angle.sin()) / a as f64).powf(2.0) + ((dx * angle.sin() + dz * angle.cos()) / c as f64).powf(2.0) - 1.0
    }
    fn rad_round(r: &mut Wg, yo: i32, height: i32, width: i32) -> i32 {
        let k = 3.5f32 - r.next_float();
        let mut scale = (1.0 - (yo as f64).powf(2.0) as f32 / (height as f32 * k)) * width as f32;
        if height > 15 + r.next_int_bound(5) {
            let t = if yo < 3 + r.next_int_bound(6) { yo / 2 } else { yo };
            scale = (1.0 - t as f32 / (height as f32 * k * 0.4)) * width as f32;
        }
        (scale / 2.0).ceil() as i32
    }
    fn rad_ellipse(yo: i32, height: i32, width: i32) -> i32 {
        let scale = (1.0 - (yo as f64).powf(2.0) as f32 / (height as f32 * 1.0)) * width as f32;
        (scale / 2.0).ceil() as i32
    }
    fn rad_steep(r: &mut Wg, yo: i32, height: i32, width: i32) -> i32 {
        let k = 1.0 + r.next_float() / 2.0;
        let scale = (1.0 - yo as f32 / (height as f32 * k)) * width as f32;
        (scale / 2.0).ceil() as i32
    }

    #[allow(clippy::too_many_arguments)]
    fn blue_ice(&self, w: &mut Region, r: &mut Wg, sea: i32, ids: &[u16; 3], x: i32, y: i32, z: i32) -> bool {
        let [blue, packed, ice] = *ids;
        if y > sea - 1 {
            return false;
        }
        if !self.cls.water[w.get(x, y, z) as usize] && !self.cls.water[w.get(x, y - 1, z) as usize] {
            return false;
        }
        // Direction.values(): 下 上 北 南 西 東（下は除く）
        const ALL: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
        if !ALL[1..].iter().any(|d| w.get(x + d.0, y + d.1, z + d.2) == packed) {
            return false;
        }
        w.set(x, y, z, blue);
        for _ in 0..200 {
            let yo = r.next_int_bound(5) - r.next_int_bound(6);
            let mut xz = 3;
            if yo < 2 {
                xz += yo / 2;
            }
            if xz >= 1 {
                let px = x + r.next_int_bound(xz) - r.next_int_bound(xz);
                let py = y + yo;
                let pz = z + r.next_int_bound(xz) - r.next_int_bound(xz);
                let b = w.get(px, py, pz);
                if self.cls.air[b as usize] || self.cls.water[b as usize] || b == packed || b == ice {
                    if ALL.iter().any(|d| w.get(px + d.0, py + d.1, pz + d.2) == blue) {
                        w.set(px, py, pz, blue);
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn under_magma(&self, w: &mut Region, r: &mut Wg, search: i32, radius: i32, prob: f32, magma: u16, x: i32, y: i32, z: i32) -> bool {
        // Column.scan（中は水・縁は水でない）の床
        if !self.cls.water[w.get(x, y, z) as usize] {
            return false;
        }
        let mut fy = y;
        let mut i = 1;
        while i < search && self.cls.water[w.get(x, fy, z) as usize] {
            fy -= 1;
            i += 1;
        }
        if self.cls.water[w.get(x, fy, z) as usize] {
            return false;
        }
        // 見える面: 形がふさがっていない（ここでは上の面で支えられないもの）
        let visible = |w: &Region, px: i32, py: i32, pz: i32| !self.cls.sturdy[w.get(px, py, pz) as usize];
        let mut any = false;
        // betweenClosedStream(bounds): x が速く、次に y、z が外
        for pz in z - radius..=z + radius {
            for py in fy - radius..=fy + radius {
                for px in x - radius..=x + radius {
                    if r.next_float() >= prob {
                        continue;
                    }
                    let b = w.get(px, py, pz);
                    if self.cls.water[b as usize] || self.cls.air[b as usize] || visible(w, px, py - 1, pz) {
                        continue;
                    }
                    if HORIZ.iter().any(|d| visible(w, px + d.0, py, pz + d.2)) {
                        continue;
                    }
                    w.set(px, py, pz, magma);
                    any = true;
                }
            }
        }
        any
    }

    #[allow(clippy::too_many_arguments)]
    fn huge_mushroom(&self, w: &mut Region, r: &mut Wg, red: bool, cap: &[u16], stem: u16, fr: i32, on: &Pred, rep: usize, x: i32, y: i32, z: i32) -> bool {
        let mut th = r.next_int_bound(3) + 4;
        if r.next_int_bound(12) == 0 {
            th *= 2;
        }
        let max_y = w.min_y + w.h - 1;
        if !(y >= w.min_y + 1 && y + th + 1 <= max_y) {
            return false;
        }
        if !self.test(w, on, x, y - 1, z, r) {
            return false;
        }
        for dy in 0..=th {
            // getTreeRadiusForHeight(-1, -1, 半径, dy)
            let rad = if red { if dy < -1 && dy >= -4 || dy == -1 { fr } else { 0 } } else if dy <= 3 { 0 } else { fr };
            for dx in -rad..=rad {
                for dz in -rad..=rad {
                    let b = w.get(x + dx, y + dy, z + dz) as usize;
                    if !self.cls.air[b] && !self.cls.leaves[b] {
                        return false;
                    }
                }
            }
        }
        let put = |w: &mut Region, px: i32, py: i32, pz: i32, s: u16| {
            let b = w.get(px, py, pz) as usize;
            if self.cls.air[b] || self.sets[rep].get(b).copied().unwrap_or(false) {
                w.set(px, py, pz, s);
            }
        };
        let bit = |up: bool, west: bool, east: bool, north: bool, south: bool| cap[(up as usize) | (west as usize) << 1 | (east as usize) << 2 | (north as usize) << 3 | (south as usize) << 4];
        if red {
            for dy in th - 3..=th {
                let radius = if dy < th { fr } else { fr - 1 };
                let center = fr - 2;
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        let xe = dx == -radius || dx == radius;
                        let ze = dz == -radius || dz == radius;
                        if dy >= th || xe != ze {
                            let s = bit(dy >= th - 1, dx < -center, dx > center, dz < -center, dz > center);
                            put(w, x + dx, y + dy, z + dz, s);
                        }
                    }
                }
            }
        } else {
            for dx in -fr..=fr {
                for dz in -fr..=fr {
                    let (minx, maxx, minz, maxz) = (dx == -fr, dx == fr, dz == -fr, dz == fr);
                    let (xe, ze) = (minx || maxx, minz || maxz);
                    if !xe || !ze {
                        let west = minx || ze && dx == 1 - fr;
                        let east = maxx || ze && dx == fr - 1;
                        let north = minz || xe && dz == 1 - fr;
                        let south = maxz || xe && dz == fr - 1;
                        put(w, x + dx, y + th, z + dz, bit(false, west, east, north, south));
                    }
                }
            }
        }
        for dy in 0..th {
            put(w, x, y + dy, z, stem);
        }
        true
    }

    fn fallen_tree(&self, w: &mut Region, r: &mut Wg, f: &Fallen, x: i32, y: i32, z: i32) {
        // 切り株
        let s = self.pick(w, &f.trunk, r, x, y, z);
        w.set(x, y, z, s);
        if f.stump_vine {
            // TrunkVineDecorator（西 東 北 南 の順に 2/3 でツタ）
            const SIDES: [((i32, i32, i32), usize); 4] = [((-1, 0, 0), 1), ((1, 0, 0), 3), ((0, 0, -1), 2), ((0, 0, 1), 0)];
            for ((dx, dy, dz), face) in SIDES {
                if r.next_int_bound(3) > 0 && self.air_at(w, x + dx, y + dy, z + dz) {
                    w.set(x + dx, y + dy, z + dz, self.vine[face]);
                }
            }
        }
        let di = r.next_int_bound(4) as usize;
        let (dx, _, dz) = HORIZ[di];
        let len = f.len.sample(r) - 2;
        let off = 2 + r.next_int_bound(2);
        let (sx, mut sy, sz) = (x + dx * off, y, z + dz * off);
        let tree_ok = |w: &Region, px: i32, py: i32, pz: i32| self.cls.tree_ok[w.get(px, py, pz) as usize];
        let solid_below = |w: &Region, px: i32, py: i32, pz: i32| self.cls.sturdy[w.get(px, py - 1, pz) as usize];
        sy += 1;
        for _ in 0..6 {
            if tree_ok(w, sx, sy, sz) && solid_below(w, sx, sy, sz) {
                break;
            }
            sy -= 1;
        }
        let mut gap = 0;
        for i in 0..len {
            let (px, pz) = (sx + dx * i, sz + dz * i);
            if !tree_ok(w, px, sy, pz) {
                return;
            }
            if !solid_below(w, px, sy, pz) {
                gap += 1;
                if gap > 2 {
                    return;
                }
            } else {
                gap = 0;
            }
        }
        let mut logs = vec![];
        for i in 0..len.max(0) {
            let (px, pz) = (sx + dx * i, sz + dz * i);
            let s = self.pick(w, &f.trunk, r, px, sy, pz);
            let s = match f.side {
                Some(sd) if s == self.pick_plain(&f.trunk) => sd[if dx != 0 { 0 } else { 1 }],
                _ => s,
            };
            w.set(px, sy, pz, s);
            logs.push((px, sy, pz));
        }
        if f.log_deco.is_empty() {
            return;
        }
        // Context: HashSet の順を y で並べ替え（同じ y なので HashSet の順のまま）
        java_set_order(&mut logs);
        for ld in &f.log_deco {
            let (prob, dirs, block) = match ld {
                LogDeco::Attached(p, d, b) => (p, d, b),
                LogDeco::Tree(d) => {
                    self.deco_more_place(w, r, d, &logs, &[], 0);
                    continue;
                }
            };
            let mut ls = logs.clone();
            shuffle(&mut ls, r);
            for (lx, ly, lz) in ls {
                if dirs.is_empty() {
                    continue;
                }
                let (ddx, ddy, ddz) = dirs[r.next_int_bound(dirs.len() as i32) as usize];
                let p = (lx + ddx, ly + ddy, lz + ddz);
                if r.next_float() <= *prob && self.air_at(w, p.0, p.1, p.2) {
                    let s = self.pick(w, block, r, p.0, p.1, p.2);
                    w.set(p.0, p.1, p.2, s);
                }
            }
        }
    }

    fn pick_plain(&self, sp: &StateP) -> u16 {
        if let StateP::S(s) = sp { *s } else { NONE }
    }

    #[allow(clippy::too_many_arguments)]
    fn root_system(&self, w: &mut Region, r: &mut Wg, c: &Root, top: usize, x: i32, y: i32, z: i32, depth: u32) -> bool {
        if !self.air_at(w, x, y, z) {
            return false;
        }
        // placeDirtAndTree
        let mut wy = y;
        let mut placed = false;
        for i in 0..c.max_h {
            wy += 1;
            if w.height(&Hm::WorldSurface, x, z) < wy {
                return true;
            }
            if self.test(w, &c.allowed, x, wy, z, r) && self.root_space(w, c, x, wy, z) {
                let below = w.get(x, wy - 1, z) as usize;
                if self.cls.lava[below] || !self.cls.motion[below] {
                    return true;
                }
                if self.place(w, r, c.tree, top, (x, wy, z), depth + 1) {
                    // placeDirt
                    for yy in y..y + i {
                        for _ in 0..c.root_tries {
                            let px = x + r.next_int_bound(c.root_r) - r.next_int_bound(c.root_r);
                            let pz = z + r.next_int_bound(c.root_r) - r.next_int_bound(c.root_r);
                            if self.is(w, c.root_rep, px, yy, pz) {
                                let s = self.pick(w, &c.root_state, r, px, yy, pz);
                                w.set(px, yy, pz, s);
                            }
                        }
                    }
                    placed = true;
                    break;
                }
            }
        }
        if placed {
            for _ in 0..c.hang_tries {
                let px = x + r.next_int_bound(c.hang_r) - r.next_int_bound(c.hang_r);
                let py = y + r.next_int_bound(c.hang_span) - r.next_int_bound(c.hang_span);
                let pz = z + r.next_int_bound(c.hang_r) - r.next_int_bound(c.hang_r);
                if self.air_at(w, px, py, pz) {
                    let s = self.pick(w, &c.hang_state, r, px, py, pz);
                    // canSurvive（垂れた根は上に支え）と、上の面が下向きにふさがっている
                    if self.cls.sturdy[w.get(px, py + 1, pz) as usize] {
                        w.set(px, py, pz, s);
                    }
                }
            }
        }
        true
    }

    fn root_space(&self, w: &Region, c: &Root, x: i32, y: i32, z: i32) -> bool {
        for i in 1..=c.space {
            let b = w.get(x, y + i, z) as usize;
            if !self.cls.air[b] && !(i + 1 <= c.water_for_tree && self.cls.water[b]) {
                return false;
            }
        }
        if c.level_dist > 0 {
            // Direction.from2DDataValue: 南 西 北 東
            for (dx, dz) in [(0, 1), (-1, 0), (0, -1), (1, 0)] {
                let (cx, cz) = (x + dx * c.level_dist, z + dz * c.level_dist);
                if self.cls.air[w.get(cx, y - c.level_dev, cz) as usize] || !self.cls.air[w.get(cx, y + c.level_dev, cz) as usize] {
                    return false;
                }
            }
        }
        true
    }
}

// ---- 26.x の木の飾り ----
impl Features {
    /// PaleMoss・CreakingHeart・ShelfMushroom を置く（logs・leaves は Context と同じく y の順）
    pub(super) fn deco_more_place(&self, w: &mut Region, r: &mut Wg, d: &Deco, logs: &[(i32, i32, i32)], leaves: &[(i32, i32, i32)], top: usize) {
        let air = |w: &Region, (x, y, z): (i32, i32, i32)| self.cls.air[w.get(x, y, z) as usize];
        match d {
            Deco::PaleMoss { leaves: lp, trunk, ground, patch, hang } => {
                // Util.shuffledCopy で乱数を使い、その並びで y がいちばん小さい最初の丸太
                let mut sh = logs.to_vec();
                if sh.is_empty() {
                    return;
                }
                shuffle(&mut sh, r);
                let mut origin = sh[0];
                for &p in &sh {
                    if p.1 < origin.1 {
                        origin = p;
                    }
                }
                if r.next_float() < *ground {
                    self.conf_place(w, r, *patch, top, (origin.0, origin.1 + 1, origin.2), 1);
                }
                let hanger = |w: &mut Region, r: &mut Wg, (x, mut y, z): (i32, i32, i32)| {
                    while air(w, (x, y - 1, z)) && r.next_float() >= 0.5 {
                        w.set(x, y, z, hang[0]);
                        y -= 1;
                    }
                    w.set(x, y, z, hang[1]);
                };
                for &(x, y, z) in logs {
                    if r.next_float() < *trunk && air(w, (x, y - 1, z)) {
                        hanger(w, r, (x, y - 1, z));
                    }
                }
                for &(x, y, z) in leaves {
                    if r.next_float() < *lp && air(w, (x, y - 1, z)) {
                        hanger(w, r, (x, y - 1, z));
                    }
                }
            }
            Deco::CreakingHeart(prob, heart) => {
                if logs.is_empty() || r.next_float() >= *prob {
                    return;
                }
                let mut sh = logs.to_vec();
                shuffle(&mut sh, r);
                // Direction.values(): 下 上 北 南 西 東
                const ALL: [(i32, i32, i32); 6] = [(0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1), (-1, 0, 0), (1, 0, 0)];
                if let Some(&(x, y, z)) = sh.iter().find(|&&(x, y, z)| ALL.iter().all(|&(dx, dy, dz)| self.cls.logs[w.get(x + dx, y + dy, z + dz) as usize])) {
                    w.set(x, y, z, *heart);
                }
            }
            Deco::ShelfMushroom(prob, ids, rep) => {
                if r.next_float() >= *prob || logs.is_empty() {
                    return;
                }
                let is_shelf = |w: &Region, (x, y, z): (i32, i32, i32)| ids.iter().any(|a| a.contains(&w.get(x, y, z)));
                let water = |w: &Region, (x, y, z): (i32, i32, i32)| self.cls.water[w.get(x, y, z) as usize];
                let ok = |w: &Region, p: (i32, i32, i32)| {
                    self.sets[*rep].get(w.get(p.0, p.1, p.2) as usize).copied().unwrap_or(false)
                        && ![(0, 0), (1, 0), (-1, 0), (0, -1), (0, 1)].iter().any(|&(dx, dz)| water(w, (p.0 + dx, p.1, p.2 + dz)))
                };
                let place = |w: &mut Region, r: &mut Wg, p: (i32, i32, i32), fi: usize| {
                    let age = r.next_int_bound(2) as usize;
                    w.set(p.0, p.1, p.2, ids[age][fi]);
                };
                // 北 東 南 西
                let step = |fi: usize| [(0, -1), (1, 0), (0, 1), (-1, 0)][fi];
                let (first, last) = (logs[0], logs[logs.len() - 1]);
                if first.1 == last.1 {
                    // 倒木: 丸太の向きに直角な 2 方向
                    let dirs: [usize; 2] = if first.0 != last.0 { [0, 2] } else { [1, 3] };
                    for &(x, y, z) in logs {
                        for fi in dirs {
                            if r.next_float() > 0.25 {
                                continue;
                            }
                            let (dx, dz) = step(fi);
                            let p = (x + dx, y, z + dz);
                            if ok(w, p) {
                                let near = |w: &Region, (qx, qy, qz): (i32, i32, i32)| (0..4).any(|k| { let (ex, ez) = step(k); is_shelf(w, (qx + ex, qy, qz + ez)) });
                                if !near(w, p) && !near(w, (x, y, z)) {
                                    place(w, r, p, fi);
                                }
                            }
                        }
                    }
                } else {
                    let f0 = r.next_int_bound(4) as usize;
                    let dirs = [f0, (f0 + 1) % 4];
                    let by = first.1;
                    for &(x, y, z) in logs {
                        if !(1..=4).contains(&(y - by)) {
                            continue;
                        }
                        for fi in dirs {
                            if r.next_float() > 0.25 {
                                continue;
                            }
                            let (dx, dz) = step(fi);
                            let p = (x + dx, y, z + dz);
                            if ok(w, p) && !is_shelf(w, (p.0, p.1 - 1, p.2)) {
                                place(w, r, p, fi);
                                break;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
