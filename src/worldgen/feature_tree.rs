//! 木の幹・葉の置き方のうち、Java 26.3 のもの（feature.rs の木の続き）。
//! 曲がる幹（ツツジ）・桜・上へ枝分かれする幹（マングローブ）と根・ポプラ。

use super::*;

/// 北 東 南 西（Plane.HORIZONTAL）の (dx, dz)
const HZ: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// 向き（HZ の番号）の軸（0 x・2 z）
fn axis_of(d: usize) -> u8 {
    if d % 2 == 1 { 0 } else { 2 }
}

/// 幹の置き方ごとの値
pub(super) enum TrunkX {
    /// BendingTrunkPlacer（葉を付け始める高さ・曲がる長さ）
    Bending { min_leaves: i32, bend: IntP },
    /// CherryTrunkPlacer（枝の数・横の長さ・始まり（上から）・終わり（上から））
    Cherry { count: IntP, hlen: IntP, start: (i32, i32), end: IntP },
    /// UpwardsBranchingTrunkPlacer（枝の段数・枝を出す確率・枝の長さ・通り抜けられるブロック）
    Upwards { steps: IntP, prob: f32, len: IntP, through: usize },
    /// PoplarTrunkPlacer（枝より上の幹の高さ・枝の数）
    Poplar { above: IntP, branches: IntP },
}

/// 根の置き方（MangroveRootPlacer）
pub(super) struct RootP {
    offset: IntP,
    /// 根（[水なし, 水の中]）
    root: [u16; 2],
    /// 根の上に置くもの（確率・ブロック）
    above: Option<(f32, u16)>,
    max_len: i32,
    max_width: i32,
    skew: f32,
    through: usize,
    muddy_in: usize,
    muddy: u16,
}

impl Parser<'_> {
    /// 26.3 の幹・葉・根の値を読む（feature.rs の tree から）
    pub(super) fn tree_more(&mut self, c: &Value) -> (Option<Box<TrunkX>>, [f32; 5], Option<Box<RootP>>) {
        let tp = &c["trunk_placer"];
        let fp = &c["foliage_placer"];
        let tx = match tp["type"].as_str().unwrap_or("").trim_start_matches("minecraft:") {
            "bending_trunk_placer" => Some(TrunkX::Bending { min_leaves: tp["min_height_for_leaves"].as_i64().unwrap_or(1) as i32, bend: IntP::parse(&tp["bend_length"]) }),
            "cherry_trunk_placer" => {
                let s = &tp["branch_start_offset_from_top"];
                Some(TrunkX::Cherry {
                    count: IntP::parse(&tp["branch_count"]),
                    hlen: IntP::parse(&tp["branch_horizontal_length"]),
                    start: (s["min_inclusive"].as_i64().unwrap_or(-4) as i32, s["max_inclusive"].as_i64().unwrap_or(-3) as i32),
                    end: IntP::parse(&tp["branch_end_offset_from_top"]),
                })
            }
            "upwards_branching_trunk_placer" => Some(TrunkX::Upwards {
                steps: IntP::parse(&tp["extra_branch_steps"]),
                prob: tp["place_branch_per_log_probability"].as_f64().unwrap_or(0.0) as f32,
                len: IntP::parse(&tp["extra_branch_length"]),
                through: self.blocks_set(&tp["can_grow_through"]),
            }),
            "poplar_trunk_placer" => Some(TrunkX::Poplar { above: IntP::parse(&tp["trunk_height_above_branches"]), branches: IntP::parse(&tp["branch_amount"]) }),
            _ => None,
        };
        let f = |k: &str| fp[k].as_f64().unwrap_or(0.0) as f32;
        let fx = [f("wide_bottom_layer_hole_chance"), f("corner_hole_chance"), f("hanging_leaves_chance"), f("hanging_leaves_extension_chance"), f("side_hole_chance")];
        let rp = &c["root_placer"];
        let root = if rp["type"].as_str().unwrap_or("").ends_with("mangrove_root_placer") {
            let m = &rp["mangrove_root_placement"];
            let s = self.reg.from_json(&rp["root_provider"]["state"]);
            let wet = if self.reg.prop(s, "waterlogged").is_some() { self.reg.with(s, "waterlogged", "true") } else { s };
            let ar = &rp["above_root_placement"];
            Some(Box::new(RootP {
                offset: IntP::parse(&rp["trunk_offset_y"]),
                root: [s, wet],
                above: if ar.is_null() { None } else { Some((ar["above_root_placement_chance"].as_f64().unwrap_or(0.0) as f32, self.reg.from_json(&ar["above_root_provider"]["state"]))) },
                max_len: m["max_root_length"].as_i64().unwrap_or(15) as i32,
                max_width: m["max_root_width"].as_i64().unwrap_or(8) as i32,
                skew: m["random_skew_chance"].as_f64().unwrap_or(0.2) as f32,
                through: self.blocks_set(&m["can_grow_through"]),
                muddy_in: self.blocks_set(&m["muddy_roots_in"]),
                muddy: self.reg.from_json(&m["muddy_roots_provider"]["state"]),
            }))
        } else {
            None
        };
        (tx.map(Box::new), fx, root)
    }
}

impl Features {
    fn in_set(&self, set: usize, b: u16) -> bool {
        self.sets[set].get(b as usize).copied().unwrap_or(false)
    }

    /// TreeFeature.validTreePos
    fn valid_tree(&self, w: &Region, x: i32, y: i32, z: i32) -> bool {
        self.cls.tree_ok[w.get(x, y, z) as usize]
    }

    /// 幹を置いて記録する（確かめは呼ぶ側）。axis: 0 x・1 y・2 z
    fn put_log(&self, w: &mut Region, r: &mut Wg, t: &Tree, (x, y, z): (i32, i32, i32), axis: u8) {
        let s = self.pick(w, &t.trunk, r, x, y, z);
        let s = self.with_axis(w, s, axis);
        w.set(x, y, z, s);
        if let Some(tr) = w.track.as_mut() {
            tr.0.push((x, y, z));
        }
    }

    fn with_axis(&self, w: &Region, s: u16, axis: u8) -> u16 {
        if axis == 1 {
            return s;
        }
        let reg = &w.ow.reg;
        if reg.prop(s, "axis").is_none() {
            return s;
        }
        let want = if axis == 0 { "x" } else { "z" };
        let st = reg.get(s);
        reg.list
            .iter()
            .position(|o| o.name == st.name && o.props.iter().all(|(k, v)| if k == "axis" { v == want } else { st.props.contains(&(k.clone(), v.clone())) }))
            .map(|i| i as u16)
            .unwrap_or(s)
    }

    /// TrunkPlacer.placeLog（validTreePos のときだけ）
    fn place_log(&self, w: &mut Region, r: &mut Wg, t: &Tree, p: (i32, i32, i32), axis: u8) -> bool {
        if !self.valid_tree(w, p.0, p.1, p.2) {
            return false;
        }
        self.put_log(w, r, t, p, axis);
        true
    }

    /// FoliagePlacer.tryPlaceLeaf（置けたら true）
    fn try_leaf(&self, w: &mut Region, r: &mut Wg, t: &Tree, (x, y, z): (i32, i32, i32)) -> bool {
        if !self.valid_tree(w, x, y, z) {
            return false;
        }
        let s = self.pick(w, &t.foliage, r, x, y, z);
        w.set(x, y, z, s);
        if let Some(tr) = w.track.as_mut() {
            tr.1.push((x, y, z));
        }
        true
    }

    /// 26.3 の幹（feature.rs の trunk から）。(x, y, z, 半径の足し, 2×2) の葉の付け所
    #[allow(clippy::too_many_arguments)]
    pub(super) fn trunk_more(&self, w: &mut Region, r: &mut Wg, t: &Tree, free: i32, x: i32, y: i32, z: i32) -> Vec<(i32, i32, i32, i32, bool)> {
        let mut out = vec![];
        let Some(tx) = t.tx.as_deref() else { return out };
        match tx {
            TrunkX::Bending { min_leaves, bend } => {
                let d = r.next_int_bound(4) as usize;
                let log_h = free - 1;
                self.dirt_at(w, r, t, x, y - 1, z);
                let mut p = (x, y, z);
                for i in 0..=log_h {
                    if i + 1 >= log_h + r.next_int_bound(2) {
                        p = (p.0 + HZ[d].0, p.1, p.2 + HZ[d].1);
                    }
                    if self.valid_tree(w, p.0, p.1, p.2) {
                        self.place_log(w, r, t, p, 1);
                    }
                    if i >= *min_leaves {
                        out.push((p.0, p.1, p.2, 0, false));
                    }
                    p.1 += 1;
                }
                let n = bend.sample(r);
                for _ in 0..=n {
                    if self.valid_tree(w, p.0, p.1, p.2) {
                        self.place_log(w, r, t, p, 1);
                    }
                    out.push((p.0, p.1, p.2, 0, false));
                    p = (p.0 + HZ[d].0, p.1, p.2 + HZ[d].1);
                }
            }
            TrunkX::Cherry { count, hlen, start, end } => {
                self.dirt_at(w, r, t, x, y - 1, z);
                let first = (free - 1 + between(r, start.0, start.1)).max(0);
                let mut second = (free - 1 + between(r, start.0, start.1 - 1)).max(0);
                if second >= first {
                    second += 1;
                }
                let n = count.sample(r);
                let middle = n == 3;
                let both = n >= 2;
                let th = if middle {
                    free
                } else if both {
                    first.max(second) + 1
                } else {
                    first + 1
                };
                for i in 0..th {
                    self.place_log(w, r, t, (x, y + i, z), 1);
                }
                if middle {
                    out.push((x, y + th, z, 0, false));
                }
                let d = r.next_int_bound(4) as usize;
                let ax = axis_of(d);
                out.push(self.cherry_branch(w, r, t, free, (x, y, z), ax, d, first, first < th - 1, hlen, end));
                if both {
                    out.push(self.cherry_branch(w, r, t, free, (x, y, z), ax, (d + 2) % 4, second, second < th - 1, hlen, end));
                }
            }
            TrunkX::Upwards { steps, prob, len, through } => {
                let ok = |w: &Region, p: (i32, i32, i32)| self.valid_tree(w, p.0, p.1, p.2) || self.in_set(*through, w.get(p.0, p.1, p.2));
                for hp in 0..free {
                    let ch = y + hp;
                    let placed = if ok(w, (x, ch, z)) {
                        self.put_log(w, r, t, (x, ch, z), 1);
                        true
                    } else {
                        false
                    };
                    if placed && hp < free - 1 && r.next_float() < *prob {
                        let d = r.next_int_bound(4) as usize;
                        let bl = len.sample(r);
                        let bp = (bl - len.sample(r) - 1).max(0);
                        let mut bs = steps.sample(r);
                        // placeBranch
                        let mut hab = ch + bp;
                        let (mut lx, mut lz) = (x, z);
                        let mut bi = bp;
                        while bi < free && bs > 0 {
                            if bi >= 1 {
                                let ph = ch + bi;
                                lx += HZ[d].0;
                                lz += HZ[d].1;
                                hab = ph;
                                if ok(w, (lx, ph, lz)) {
                                    self.put_log(w, r, t, (lx, ph, lz), 1);
                                    hab += 1;
                                }
                                out.push((lx, ph, lz, 0, false));
                            }
                            bi += 1;
                            bs -= 1;
                        }
                        if hab - ch > 1 {
                            out.push((lx, hab, lz, 0, false));
                            out.push((lx, hab - 2, lz, 0, false));
                        }
                    }
                    if hp == free - 1 {
                        out.push((x, ch + 1, z, 0, false));
                    }
                }
            }
            TrunkX::Poplar { above, branches } => {
                self.dirt_at(w, r, t, x, y - 1, z);
                let up = free - above.sample(r);
                for i in 0..free {
                    self.place_log(w, r, t, (x, y + i, z), 1);
                    // Direction.allShuffled（下 上 北 南 西 東 を混ぜて、横だけ）
                    let mut all = [6usize, 7, 0, 2, 3, 1];
                    for k in (1..all.len()).rev() {
                        let j = r.next_int_bound(k as i32 + 1) as usize;
                        all.swap(k, j);
                    }
                    if up - 1 == i {
                        let dirs: Vec<usize> = all.iter().copied().filter(|&d| d < 4).collect();
                        let n = branches.sample(r);
                        for &d in dirs.iter().take(n.max(0) as usize) {
                            self.place_log(w, r, t, (x + HZ[d].0, y + i, z + HZ[d].1), axis_of(d));
                        }
                    }
                }
                out.push((x, y + up, z, 0, false));
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn cherry_branch(&self, w: &mut Region, r: &mut Wg, t: &Tree, th: i32, o: (i32, i32, i32), ax: u8, d: usize, off: i32, cont: bool, hlen: &IntP, end: &IntP) -> (i32, i32, i32, i32, bool) {
        let mut p = (o.0, o.1 + off, o.2);
        let end_off = th - 1 + end.sample(r);
        let away = cont || end_off < off;
        let dist = hlen.sample(r) + if away { 1 } else { 0 };
        let e = (o.0 + HZ[d].0 * dist, o.1 + end_off, o.2 + HZ[d].1 * dist);
        for _ in 0..if away { 2 } else { 1 } {
            p = (p.0 + HZ[d].0, p.1, p.2 + HZ[d].1);
            self.place_log(w, r, t, p, ax);
        }
        let vy = if e.1 > p.1 { 1 } else { -1 };
        loop {
            let dist = (e.0 - p.0).abs() + (e.1 - p.1).abs() + (e.2 - p.2).abs();
            if dist == 0 {
                return (e.0, e.1 + 1, e.2, 0, false);
            }
            let ch = (e.1 - p.1).abs() as f32 / dist as f32;
            let vert = r.next_float() < ch;
            if vert {
                p.1 += vy;
            } else {
                p = (p.0 + HZ[d].0, p.1, p.2 + HZ[d].1);
            }
            self.place_log(w, r, t, p, if vert { 1 } else { ax });
        }
    }

    /// 26.3 の葉（feature.rs の foliage から）。rad は葉の半径＋付け所の足し
    #[allow(clippy::too_many_arguments)]
    pub(super) fn foliage_more(&self, w: &mut Region, r: &mut Wg, t: &Tree, fh: i32, rad: i32, offset: i32, pos: (i32, i32, i32), dbl: bool) {
        let o = (pos.0, pos.1 + offset, pos.2);
        let cr = rad - 1;
        match t.fk {
            FolK::Cherry => {
                self.cherry_row(w, r, t, o, cr - 2, fh - 3, dbl);
                self.cherry_row(w, r, t, o, cr - 1, fh - 4, dbl);
                let mut y = fh - 5;
                while y >= 0 {
                    self.cherry_row(w, r, t, o, cr, y, dbl);
                    y -= 1;
                }
                self.hanging_row(w, r, t, o, cr, -1, dbl);
                self.hanging_row(w, r, t, o, cr - 1, -2, dbl);
            }
            FolK::Poplar => {
                let flip = r.next_bool();
                self.poplar_row(w, r, t, o, cr - 2, fh - 1, dbl, fh, flip);
                self.poplar_row(w, r, t, o, cr - 1, fh - 2, dbl, fh, flip);
                self.poplar_row(w, r, t, o, cr - 1, fh - 3, dbl, fh, flip);
                let mut y = fh - 4;
                while y >= 1 {
                    self.poplar_row(w, r, t, o, cr, y, dbl, fh, flip);
                    y -= 1;
                }
                self.poplar_logs(w, r, t, o, cr, fh - 4, dbl, fh, flip);
                self.poplar_row(w, r, t, o, cr - 1, 0, dbl, fh, flip);
                self.poplar_row(w, r, t, o, (cr - 2).clamp(1, 2), -1, dbl, fh, flip);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cherry_row(&self, w: &mut Region, r: &mut Wg, t: &Tree, o: (i32, i32, i32), cr: i32, y: i32, dbl: bool) {
        let e = if dbl { 1 } else { 0 };
        let [wide, corner_c, ..] = t.fx;
        for dx in -cr..=cr + e {
            for dz in -cr..=cr + e {
                let (ax, az) = if dbl { (dx.abs().min((dx - 1).abs()), dz.abs().min((dz - 1).abs())) } else { (dx.abs(), dz.abs()) };
                let skip = if y == -1 && (ax == cr || az == cr) && r.next_float() < wide {
                    true
                } else {
                    let corner = ax == cr && az == cr;
                    if cr > 2 { corner || (ax + az > cr * 2 - 2 && r.next_float() < corner_c) } else { corner && r.next_float() < corner_c }
                };
                if !skip {
                    self.try_leaf(w, r, t, (o.0 + dx, o.1 + y, o.2 + dz));
                }
            }
        }
    }

    /// placeLeavesRowWithHangingLeavesBelow
    #[allow(clippy::too_many_arguments)]
    fn hanging_row(&self, w: &mut Region, r: &mut Wg, t: &Tree, o: (i32, i32, i32), cr: i32, y: i32, dbl: bool) {
        self.cherry_row(w, r, t, o, cr, y, dbl);
        let [_, _, hang, ext, _] = t.fx;
        let e = if dbl { 1 } else { 0 };
        let logp = (o.0, o.1 - 1, o.2);
        let is_set = |w: &Region, p: (i32, i32, i32)| w.track.as_ref().is_some_and(|tr| tr.1.contains(&p));
        for along in 0..4usize {
            let to = (along + 1) % 4;
            let off_to = if to == 1 || to == 2 { cr + e } else { cr };
            let mut p = (o.0 + HZ[to].0 * off_to - HZ[along].0 * cr, o.1 + y - 1, o.2 + HZ[to].1 * off_to - HZ[along].1 * cr);
            let mut k = -cr;
            while k < cr + e {
                if is_set(w, (p.0, p.1 + 1, p.2)) && self.extension(w, r, t, hang, logp, p) {
                    self.extension(w, r, t, ext, logp, (p.0, p.1 - 1, p.2));
                }
                k += 1;
                p = (p.0 + HZ[along].0, p.1, p.2 + HZ[along].1);
            }
        }
    }

    fn extension(&self, w: &mut Region, r: &mut Wg, t: &Tree, chance: f32, logp: (i32, i32, i32), p: (i32, i32, i32)) -> bool {
        if (p.0 - logp.0).abs() + (p.1 - logp.1).abs() + (p.2 - logp.2).abs() >= 7 {
            return false;
        }
        if r.next_float() > chance {
            return false;
        }
        self.try_leaf(w, r, t, p)
    }

    fn poplar_cut(dx: i32, dz: i32, cr: i32, partial: bool, flip: bool) -> i32 {
        let small = if flip { (dx > 0 && dz > 0) || (dz < 0 && dx < 0) } else { (dx > 0 && dz < 0) || (dz > 0 && dx < 0) };
        if small {
            cr - 1
        } else if partial {
            cr + 1
        } else {
            cr
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn poplar_row(&self, w: &mut Region, r: &mut Wg, t: &Tree, o: (i32, i32, i32), cr: i32, y: i32, dbl: bool, fh: i32, flip: bool) {
        let e = if dbl { 1 } else { 0 };
        let side = t.fx[4];
        let partial = fh - 1 == y || fh - 2 == y;
        for dx in -cr..=cr + e {
            for dz in -cr..=cr + e {
                let cut = Self::poplar_cut(dx, dz, cr, partial, flip);
                let (ax, az) = (dx.abs(), dz.abs());
                let skip = if partial && (ax == cr || az == cr) {
                    true
                } else {
                    let extra = if r.next_float() <= side { 1 } else { 0 };
                    ax + az > cr * 2 - (cut + extra)
                };
                if !skip {
                    self.try_leaf(w, r, t, (o.0 + dx, o.1 + y, o.2 + dz));
                }
            }
        }
    }

    /// replaceLeavesWithLog（葉の中の横向きの幹。葉として記録される）
    #[allow(clippy::too_many_arguments)]
    fn poplar_logs(&self, w: &mut Region, r: &mut Wg, t: &Tree, o: (i32, i32, i32), cr: i32, y: i32, dbl: bool, fh: i32, flip: bool) {
        let e = if dbl { 1 } else { 0 };
        let partial = fh - 1 == y || fh - 2 == y;
        for dx in -cr..=cr + e {
            for dz in -cr..=cr + e {
                let (ax, az) = (dx.abs(), dz.abs());
                let cut = Self::poplar_cut(dx, dz, cr, partial, flip);
                if ax + az <= cr * 2 - (cut + 2) && ((az == 0 && cr - ax >= 4) || (ax == 0 && cr - az >= 4)) {
                    let p = (o.0 + dx, o.1 + y, o.2 + dz);
                    let leaf = self.pick(w, &t.foliage, r, p.0, p.1, p.2);
                    if w.get(p.0, p.1, p.2) == leaf {
                        let s = self.pick(w, &t.trunk, r, p.0, p.1, p.2);
                        let s = self.with_axis(w, s, if az == 0 { 0 } else { 2 });
                        w.set(p.0, p.1, p.2, s);
                        if let Some(tr) = w.track.as_mut() {
                            tr.1.push(p);
                        }
                    }
                }
            }
        }
    }

    /// MangroveRootPlacer.placeRoots（置けなければ false）
    pub(super) fn roots(&self, w: &mut Region, r: &mut Wg, rp: &RootP, origin: (i32, i32, i32), to: (i32, i32, i32)) -> bool {
        let can = |w: &Region, p: (i32, i32, i32)| self.valid_tree(w, p.0, p.1, p.2) || self.in_set(rp.through, w.get(p.0, p.1, p.2));
        let mut y = origin.1;
        while y < to.1 {
            if !can(w, (origin.0, y, origin.2)) {
                return false;
            }
            y += 1;
        }
        let mut list = vec![(to.0, to.1 - 1, to.2)];
        for (d, &(dx, dz)) in HZ.iter().enumerate() {
            let p = (to.0 + dx, to.1, to.2 + dz);
            let mut v = vec![];
            if !self.sim_roots(w, r, rp, p, d, to, &mut v, 0) {
                return false;
            }
            list.extend(v);
            list.push(p);
        }
        for p in list {
            let b = w.get(p.0, p.1, p.2);
            let wet = self.cls.water[b as usize];
            if self.in_set(rp.muddy_in, b) {
                w.set(p.0, p.1, p.2, rp.muddy);
            } else if can(w, p) {
                w.set(p.0, p.1, p.2, rp.root[wet as usize]);
                if let Some((ch, s)) = rp.above {
                    if r.next_float() < ch && self.cls.air[w.get(p.0, p.1 + 1, p.2) as usize] {
                        w.set(p.0, p.1 + 1, p.2, s);
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn sim_roots(&self, w: &Region, r: &mut Wg, rp: &RootP, p: (i32, i32, i32), d: usize, o: (i32, i32, i32), out: &mut Vec<(i32, i32, i32)>, layer: i32) -> bool {
        if layer == rp.max_len || out.len() as i32 > rp.max_len {
            return false;
        }
        let below = (p.0, p.1 - 1, p.2);
        let next = (p.0 + HZ[d].0, p.1, p.2 + HZ[d].1);
        let width = (p.0 - o.0).abs() + (p.1 - o.1).abs() + (p.2 - o.2).abs();
        let cand: Vec<(i32, i32, i32)> = if width > rp.max_width - 3 && width <= rp.max_width {
            if r.next_float() < rp.skew { vec![below, (next.0, next.1 - 1, next.2)] } else { vec![below] }
        } else if width > rp.max_width || r.next_float() < rp.skew {
            vec![below]
        } else if r.next_bool() {
            vec![next]
        } else {
            vec![below]
        };
        for q in cand {
            if self.valid_tree(w, q.0, q.1, q.2) || self.in_set(rp.through, w.get(q.0, q.1, q.2)) {
                out.push(q);
                if !self.sim_roots(w, r, rp, q, d, o, out, layer + 1) {
                    return false;
                }
            }
        }
        true
    }
}

impl RootP {
    pub(super) fn offset_y(&self, r: &mut Wg) -> i32 {
        self.offset.sample(r)
    }
}
