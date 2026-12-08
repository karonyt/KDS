//! スカルクの広がり（Java 26.3 の SculkPatchFeature・SculkSpreader・SculkBlock・SculkVeinBlock・MultifaceSpreader を移したもの）。
//! 古代都市の部品（sculk_patch_ancient_city）と、ディープダークの地物（sculk_patch_deep_dark）が使う。
//!
//! - 向きの番号は Java の Direction.values() の順: 0 下・1 上・2 北・3 南・4 西・5 東。
//! - 面が埋まっているか（isFaceSturdy・canAttachTo・isCollisionShapeFullBlock）は名前と状態からの近似（Faces）。
//! - 乱数は Java と同じ順に引く（Direction.allShuffled は 5 回、となり 18 か所の混ぜは 17 回）。

use super::super::blocks::BlockReg;
use super::super::structure::{JRand, Level};
use super::Cls;
use std::collections::HashMap;

const STEP: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
const NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const WL: u8 = 1 << 6;

// 調べる用の数（KARO_SCULK_DEBUG=1 で、広がり 1 回ごとに出す）
thread_local! {
    static DBG: std::cell::RefCell<[u32; 8]> = const { std::cell::RefCell::new([0; 8]) };
}
fn dbg(i: usize) {
    DBG.with(|d| d.borrow_mut()[i] += 1);
}

fn opp(d: usize) -> usize {
    d ^ 1
}
fn axis(d: usize) -> usize {
    d / 2
}
fn add(p: [i32; 3], d: usize) -> [i32; 3] {
    [p[0] + STEP[d][0], p[1] + STEP[d][1], p[2] + STEP[d][2]]
}

/// SculkPatchFeature の設定
#[derive(Clone, Debug)]
pub struct Cfg {
    pub charge_count: i32,
    pub amount_per_charge: i32,
    pub spread_attempts: i32,
    pub growth_rounds: i32,
    pub spread_rounds: i32,
}

impl Cfg {
    pub fn parse(c: &serde_json::Value) -> Cfg {
        let g = |k: &str, d: i64| c[k].as_i64().unwrap_or(d) as i32;
        Cfg { charge_count: g("charge_count", 10), amount_per_charge: g("amount_per_charge", 32), spread_attempts: g("spread_attempts", 64), growth_rounds: g("growth_rounds", 0), spread_rounds: g("spread_rounds", 1) }
    }
}

/// 使う状態の番号と、状態ごとの性質
#[derive(Default)]
pub struct Sculk {
    sculk: u16,
    catalyst: u16,
    /// [乾いた, 水の中]
    sensor: [u16; 2],
    /// can_summon=true の [乾いた, 水の中]
    shrieker: [u16; 2],
    /// 面のビット（0..6）＋ 水 (bit 6) → 番号
    vein: Vec<u16>,
    /// 状態ごと: 脈なら面のビット、ほかは 0xFF
    vein_bits: Vec<u8>,
    /// 状態ごと: 面が埋まっている（canAttachTo: 支えの形か当たりの形）向きのビット
    attach: Vec<u8>,
    /// 状態ごと: isFaceSturdy の向きのビット
    sturdy: Vec<u8>,
    /// 状態ごと: 当たりの形が丸ごとのブロック
    cube: Vec<bool>,
    repl_wg: Vec<bool>,
    repl: Vec<bool>,
    /// canBeReplaced
    can_replace: Vec<bool>,
    air: Vec<bool>,
    fire: Vec<bool>,
    /// 0 なし・1 水の源・2 流れる水・3 そのほか（溶岩）
    fluid: Vec<u8>,
    /// minecraft:water のブロック（水入りでない）
    water_block: Vec<bool>,
    inhibitor: Vec<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Beh {
    Sculk,
    Vein,
    Default,
}

impl Sculk {
    /// 状態を登録する（Cls を作る前に呼ぶ）
    pub fn register(reg: &mut BlockReg) -> Sculk {
        let mut s = Sculk { sculk: reg.id("minecraft:sculk", &[]), catalyst: reg.id("minecraft:sculk_catalyst", &[("bloom", "false")]), ..Default::default() };
        for (i, wl) in ["false", "true"].iter().enumerate() {
            s.sensor[i] = reg.id("minecraft:sculk_sensor", &[("power", "0"), ("sculk_sensor_phase", "inactive"), ("waterlogged", wl)]);
            s.shrieker[i] = reg.id("minecraft:sculk_shrieker", &[("can_summon", "true"), ("shrieking", "false"), ("waterlogged", wl)]);
        }
        for bits in 0..128u8 {
            let mut p: Vec<(&str, &str)> = (0..6).map(|d| (NAMES[d], if bits & (1 << d) != 0 { "true" } else { "false" })).collect();
            p.push(("waterlogged", if bits & WL != 0 { "true" } else { "false" }));
            s.vein.push(reg.id("minecraft:sculk_vein", &p));
        }
        s
    }

    /// 状態ごとの性質を作る（Cls ができてから）
    pub(super) fn finish(&mut self, reg: &BlockReg, cls: &Cls, tags: &serde_json::Value) {
        let n = reg.list.len();
        let tag = |k: &str| -> Vec<String> { tags[k].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect() };
        let wg = tag("minecraft:sculk_replaceable_world_gen");
        let rp = tag("minecraft:sculk_replaceable");
        let mut inh = tag("minecraft:sculk_growth_inhibitors");
        if inh.is_empty() {
            inh = vec!["minecraft:sculk_sensor".into(), "minecraft:sculk_shrieker".into()];
        }
        let fire = tag("minecraft:fire");
        let mut vein_of: HashMap<u16, u8> = HashMap::new();
        for (b, &id) in self.vein.iter().enumerate() {
            vein_of.insert(id, b as u8);
        }
        for i in 0..n {
            let s = &reg.list[i];
            let nm = s.name.as_str();
            let short = nm.trim_start_matches("minecraft:");
            let prop = |k: &str| s.props.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
            self.vein_bits.push(vein_of.get(&(i as u16)).copied().unwrap_or(0xFF));
            self.repl_wg.push(wg.iter().any(|x| x == nm));
            self.repl.push(rp.iter().any(|x| x == nm));
            self.inhibitor.push(inh.iter().any(|x| x == nm));
            self.fire.push(fire.iter().any(|x| x == nm));
            self.air.push(cls.air[i]);
            self.water_block.push(short == "water");
            let wl = prop("waterlogged") == Some("true");
            self.fluid.push(if short == "water" {
                if prop("level").unwrap_or("0") == "0" { 1 } else { 2 }
            } else if short == "lava" {
                3
            } else if wl {
                1
            } else {
                0
            });
            self.can_replace.push(cls.replaceable[i] || cls.water[i] || cls.lava[i] || short == "fire" || short == "soul_fire");
            // 面（近似）
            let all = 0x3Fu8;
            let dir = |v: Option<&str>| v.and_then(|v| NAMES.iter().position(|n| *n == v));
            let (sup, col, cube): (u8, u8, bool) = if !cls.motion[i] {
                (0, 0, false)
            } else if cls.leaves[i] {
                (0, all, true)
            } else if short.ends_with("_slab") {
                match prop("type") {
                    Some("bottom") => (1, 1, false),
                    Some("top") => (2, 2, false),
                    _ => (all, all, true),
                }
            } else if short.ends_with("_stairs") {
                let back = dir(prop("facing")).map(|d| 1u8 << d).unwrap_or(0);
                let m = if prop("half") == Some("top") { 2 } else { 1 } | back;
                (m, m, false)
            } else if short.ends_with("_trapdoor") {
                let m = if prop("open") == Some("true") {
                    dir(prop("facing")).map(|d| 1u8 << opp(d)).unwrap_or(0)
                } else if prop("half") == Some("top") {
                    2
                } else {
                    1
                };
                (m, m, false)
            } else if short == "snow" {
                if prop("layers") == Some("8") { (all, all, true) } else { (1, if prop("layers") == Some("1") { 0 } else { 1 }, false) }
            } else if short.ends_with("carpet")
                || matches!(short, "sculk_sensor" | "calibrated_sculk_sensor" | "sculk_shrieker" | "daylight_detector" | "stonecutter" | "enchanting_table" | "farmland" | "dirt_path")
                || short.ends_with("_bed")
            {
                (1, 1, false)
            } else if matches!(short, "soul_sand" | "mud") {
                (all, 1, false)
            } else if !cls.sturdy[i] {
                // 柵・壁・松明・ランタン・チェストなど（面は埋まらない）
                (0, 0, false)
            } else {
                (all, all, true)
            };
            self.attach.push(sup | col);
            self.sturdy.push(sup);
            self.cube.push(cube);
        }
    }

    fn beh(&self, b: u16) -> Beh {
        if b == self.sculk {
            Beh::Sculk
        } else if self.vein_bits[b as usize] != 0xFF {
            Beh::Vein
        } else {
            Beh::Default
        }
    }
    fn is_vein(&self, b: u16) -> bool {
        self.vein_bits[b as usize] != 0xFF
    }
    fn has_face(&self, b: u16, d: usize) -> bool {
        let v = self.vein_bits[b as usize];
        v != 0xFF && v & (1 << d) != 0
    }
    fn faces(&self, b: u16) -> u8 {
        let v = self.vein_bits[b as usize];
        if v == 0xFF { 0 } else { v & 0x3F }
    }
    fn attach_ok(&self, w: &dyn Level, p: [i32; 3], d: usize) -> bool {
        // canAttachTo(level, pos, d): となりの、こちらを向いた面が埋まっている
        let n = add(p, d);
        self.attach[w.get(n[0], n[1], n[2]) as usize] & (1 << opp(d)) != 0
    }
    fn sturdy_face(&self, b: u16, d: usize) -> bool {
        self.sturdy[b as usize] & (1 << d) != 0
    }
    fn get(w: &dyn Level, p: [i32; 3]) -> u16 {
        w.get(p[0], p[1], p[2])
    }

    // ---- MultifaceSpreader（SculkVeinSpreaderConfig） ----

    /// stateCanBeReplaced
    fn can_be_replaced(&self, w: &dyn Level, src: [i32; 3], p: [i32; 3], f: usize, existing: u16) -> bool {
        let against = Self::get(w, add(p, f));
        if against == self.sculk || against == self.catalyst {
            return false;
        }
        let man = (src[0] - p[0]).abs() + (src[1] - p[1]).abs() + (src[2] - p[2]).abs();
        if man == 2 {
            let n = add(src, opp(f));
            if self.sturdy_face(Self::get(w, n), f) {
                return false;
            }
        }
        let e = existing as usize;
        if self.fluid[e] == 3 {
            return false;
        }
        if self.fire[e] {
            return false;
        }
        self.can_replace[e] || self.air[e] || self.is_vein(existing) || (self.water_block[e] && self.fluid[e] == 1)
    }

    /// isValidStateForPlacement
    fn valid_for(&self, w: &dyn Level, old: u16, p: [i32; 3], f: usize) -> bool {
        (!self.is_vein(old) || !self.has_face(old, f)) && self.attach_ok(w, p, f)
    }

    /// 広がり先（types: 0 同じ所・1 同じ面・2 回り込み）
    fn spread_pos(&self, w: &dyn Level, types: &[u8], state: u16, pos: [i32; 3], face: usize, dir: usize) -> Option<([i32; 3], usize)> {
        if axis(dir) == axis(face) {
            return None;
        }
        if !self.is_vein(state) || (self.has_face(state, face) && !self.has_face(state, dir)) {
            for &t in types {
                let sp = match t {
                    0 => (pos, dir),
                    1 => (add(pos, dir), face),
                    _ => (add(add(pos, dir), face), opp(dir)),
                };
                let ex = Self::get(w, sp.0);
                if self.can_be_replaced(w, pos, sp.0, sp.1, ex) && self.valid_for(w, ex, sp.0, sp.1) {
                    return Some(sp);
                }
            }
        }
        None
    }

    /// spreadToFace（placeBlock）
    fn place_face(&self, w: &mut dyn Level, (p, f): ([i32; 3], usize)) -> bool {
        let old = Self::get(w, p);
        if !self.valid_for(w, old, p, f) {
            return false;
        }
        let base = if self.is_vein(old) {
            self.vein_bits[old as usize]
        } else if self.fluid[old as usize] == 1 {
            WL
        } else {
            0
        };
        w.set(p[0], p[1], p[2], self.vein[(base | (1 << f)) as usize]);
        true
    }

    /// spreadAll（数）
    fn spread_all(&self, w: &mut dyn Level, types: &[u8], state: u16, pos: [i32; 3]) -> i64 {
        let mut n = 0;
        for face in 0..6 {
            if self.is_vein(state) && !self.has_face(state, face) {
                continue;
            }
            for dir in 0..6 {
                if let Some(sp) = self.spread_pos(w, types, state, pos, face, dir) {
                    if self.place_face(w, sp) {
                        n += 1;
                    }
                }
            }
        }
        n
    }

    // ---- SculkVeinBlock ----

    fn regrow(&self, w: &mut dyn Level, pos: [i32; 3], existing: u16, facings: u8) -> bool {
        let mut bits = 0u8;
        for d in 0..6 {
            if facings & (1 << d) != 0 && self.attach_ok(w, pos, d) {
                bits |= 1 << d;
            }
        }
        if bits == 0 {
            return false;
        }
        if self.fluid[existing as usize] != 0 {
            bits |= WL;
        }
        w.set(pos[0], pos[1], pos[2], self.vein[bits as usize]);
        true
    }

    fn vein_discharged(&self, w: &mut dyn Level, state: u16, pos: [i32; 3]) {
        if !self.is_vein(state) {
            return;
        }
        let mut bits = self.vein_bits[state as usize];
        for d in 0..6 {
            if bits & (1 << d) != 0 && Self::get(w, add(pos, d)) == self.sculk {
                bits &= !(1 << d);
            }
        }
        let st = if bits & 0x3F == 0 {
            // その場の液体（水入りの脈なら水）
            let here = Self::get(w, pos);
            if self.fluid[here as usize] != 0 { super::super::blocks::WATER } else { super::super::blocks::AIR }
        } else {
            self.vein[bits as usize]
        };
        w.set(pos[0], pos[1], pos[2], st);
    }

    fn place_sculk(&self, w: &mut dyn Level, pos: [i32; 3], r: &mut dyn JRand) -> bool {
        let state = Self::get(w, pos);
        for support in shuffled6(r) {
            if !self.has_face(state, support) {
                continue;
            }
            let sp = add(pos, support);
            if !self.repl_wg[Self::get(w, sp) as usize] {
                continue;
            }
            w.set(sp[0], sp[1], sp[2], self.sculk);
            self.spread_all(w, &[0, 1, 2], self.sculk, sp);
            let skip = opp(support);
            for d in 0..6 {
                if d == skip {
                    continue;
                }
                let vp = add(sp, d);
                let pv = Self::get(w, vp);
                if self.is_vein(pv) {
                    self.vein_discharged(w, pv, vp);
                }
            }
            return true;
        }
        false
    }

    // ---- SculkBlock ----

    fn can_place_growth(&self, w: &dyn Level, p: [i32; 3]) -> bool {
        let above = Self::get(w, add(p, 1)) as usize;
        if !(self.air[above] || self.water_block[above]) {
            return false;
        }
        let mut n = 0;
        for z in p[2] - 4..=p[2] + 4 {
            for y in p[1]..=p[1] + 2 {
                for x in p[0] - 4..=p[0] + 4 {
                    if self.inhibitor[w.get(x, y, z) as usize] {
                        n += 1;
                        if n > 2 {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    fn use_charge(&self, beh: Beh, c: &Cursor, w: &mut dyn Level, origin: [i32; 3], r: &mut dyn JRand, spread: bool) -> i32 {
        match beh {
            Beh::Default => {
                if c.decay_delay > 0 {
                    c.charge
                } else {
                    0
                }
            }
            Beh::Vein => {
                if spread && self.place_sculk(w, c.pos, r) {
                    c.charge - 1
                } else if r.next_int(5) == 0 {
                    (c.charge as f32 * 0.5).floor() as i32
                } else {
                    c.charge
                }
            }
            Beh::Sculk => {
                let charge = c.charge;
                if charge == 0 || r.next_int(5) != 0 {
                    return charge;
                }
                let p = c.pos;
                let d2 = sq(p[0] - origin[0]) + sq(p[1] - origin[1]) + sq(p[2] - origin[2]);
                let close = (d2 as f64) < 1.0;
                dbg(3);
                if !close && self.can_place_growth(w, p) {
                    dbg(4);
                    if r.next_int(50) < charge {
                        dbg(5);
                        let g = add(p, 1);
                        let wet = self.fluid[Self::get(w, g) as usize] != 0;
                        let st = if r.next_int(11) == 0 { self.shrieker[wet as usize] } else { self.sensor[wet as usize] };
                        w.set(g[0], g[1], g[2], st);
                    }
                    (charge - 50).max(0)
                } else if r.next_int(10) != 0 {
                    charge
                } else if close {
                    charge - 1
                } else {
                    // getDecayPenalty
                    let outer = ((d2 as f64).sqrt() as f32 - 1.0).powi(2);
                    let reach = sq(24 - 1);
                    let f = (outer / reach as f32).min(1.0);
                    charge - ((charge as f32 * f * 0.5) as i32).max(1)
                }
            }
        }
    }

    fn spread_vein(&self, beh: Beh, w: &mut dyn Level, pos: [i32; 3], state: u16, facings: Option<u8>) -> bool {
        match (beh, facings) {
            (Beh::Default, None) => {
                let s = Self::get(w, pos);
                self.spread_all(w, &[0], s, pos) > 0
            }
            (Beh::Default, Some(f)) if f != 0 => {
                if !self.air[state as usize] && !(self.fluid[state as usize] == 1 || self.fluid[state as usize] == 2) {
                    false
                } else {
                    self.regrow(w, pos, state, f)
                }
            }
            _ => self.spread_all(w, &[0, 1, 2], state, pos) > 0,
        }
    }

    // ---- SculkSpreader.ChargeCursor ----

    fn update(&self, c: &mut Cursor, w: &mut dyn Level, origin: [i32; 3], r: &mut dyn JRand, spread: bool) {
        if c.charge <= 0 {
            return;
        }
        if c.update_delay > 0 {
            c.update_delay -= 1;
            return;
        }
        let mut cur = Self::get(w, c.pos);
        let mut beh = self.beh(cur);
        dbg(match beh {
            Beh::Sculk => 0,
            Beh::Vein => 1,
            Beh::Default => 2,
        });
        if spread && self.spread_vein(beh, w, c.pos, cur, c.facings) && beh != Beh::Sculk {
            cur = Self::get(w, c.pos);
            beh = self.beh(cur);
        }
        c.charge = self.use_charge(beh, c, w, origin, r, spread);
        if c.charge <= 0 {
            if beh == Beh::Vein {
                self.vein_discharged(w, cur, c.pos);
            }
            return;
        }
        let to = self.movement_pos(w, c.pos, r, origin);
        if beh == Beh::Vein {
            self.vein_discharged(w, cur, c.pos);
        }
        match to {
            Some(t) => {
                c.pos = t;
                cur = Self::get(w, t);
            }
            None => {
                c.charge = 0;
                return;
            }
        }
        if self.beh(cur) != Beh::Default {
            c.facings = Some(self.faces(cur));
        }
        c.decay_delay = if beh == Beh::Default { (c.decay_delay - 1).max(0) } else { 1 };
        c.update_delay = 1;
    }

    fn movement_pos(&self, w: &dyn Level, pos: [i32; 3], r: &mut dyn JRand, origin: [i32; 3]) -> Option<[i32; 3]> {
        let mut offs = non_corner();
        shuffle(&mut offs, r);
        let mut best = pos;
        for o in offs {
            let n = [pos[0] + o[0], pos[1] + o[1], pos[2] + o[2]];
            if sq(origin[0] - n[0]) + sq(origin[2] - n[2]) > 144 {
                continue;
            }
            let t = Self::get(w, n);
            if self.beh(t) == Beh::Default || !self.unobstructed(w, pos, n) {
                continue;
            }
            best = n;
            if self.is_vein(t) && (0..6).any(|d| self.has_face(t, d) && self.repl[Self::get(w, add(n, d)) as usize]) {
                break;
            }
        }
        if best == pos { None } else { Some(best) }
    }

    fn unobstructed(&self, w: &dyn Level, from: [i32; 3], to: [i32; 3]) -> bool {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        if d[0].abs() + d[1].abs() + d[2].abs() == 1 {
            return true;
        }
        let dx = if d[0] < 0 { 4 } else { 5 };
        let dy = if d[1] < 0 { 0 } else { 1 };
        let dz = if d[2] < 0 { 2 } else { 3 };
        let ok = |dir: usize| !self.sturdy_face(Self::get(w, add(from, dir)), opp(dir));
        if d[0] == 0 {
            ok(dy) || ok(dz)
        } else if d[1] == 0 {
            ok(dx) || ok(dz)
        } else {
            ok(dx) || ok(dy)
        }
    }

    // ---- SculkPatchFeature ----

    /// 置く（置けなければ false。カタリスト・シュリーカーは 26.3 のデータの sequence／overlay の側）
    pub fn patch(&self, cfg: &Cfg, w: &mut dyn Level, r: &mut dyn JRand, origin: [i32; 3]) -> bool {
        let start = Self::get(w, origin);
        if self.beh(start) == Beh::Default {
            let s = start as usize;
            if !self.air[s] && !(self.water_block[s] && self.fluid[s] == 1) {
                return false;
            }
            if !(0..6).any(|d| self.cube[Self::get(w, add(origin, d)) as usize]) {
                return false;
            }
        }
        let mut cursors: Vec<Cursor> = vec![];
        for round in 0..cfg.spread_rounds + cfg.growth_rounds {
            for _ in 0..cfg.charge_count {
                let mut charge = cfg.amount_per_charge;
                while charge > 0 {
                    let cc = charge.min(1000);
                    if cursors.len() < 32 {
                        cursors.push(Cursor { pos: origin, charge: cc, update_delay: 0, decay_delay: 1, facings: None });
                    }
                    charge -= cc;
                }
            }
            let spread = round < cfg.spread_rounds;
            for _ in 0..cfg.spread_attempts {
                if cursors.is_empty() {
                    continue;
                }
                let mut done: Vec<Cursor> = vec![];
                let mut at: HashMap<[i32; 3], usize> = HashMap::new();
                for mut c in std::mem::take(&mut cursors) {
                    let cd = (c.pos[0] - origin[0]).abs().max((c.pos[1] - origin[1]).abs()).max((c.pos[2] - origin[2]).abs());
                    if cd > 1024 {
                        continue;
                    }
                    self.update(&mut c, w, origin, r, spread);
                    if c.charge <= 0 {
                        continue;
                    }
                    match at.get(&c.pos) {
                        None => {
                            at.insert(c.pos, done.len());
                            done.push(c);
                        }
                        Some(&e) => {
                            let smaller = c.charge < done[e].charge;
                            done.push(c);
                            if smaller {
                                at.insert(done[done.len() - 1].pos, done.len() - 1);
                            }
                        }
                    }
                }
                cursors = done;
            }
            cursors.clear();
        }
        if std::env::var("KARO_SCULK_DEBUG").is_ok() {
            DBG.with(|d| {
                let v = std::mem::take(&mut *d.borrow_mut());
                eprintln!("スカルク {origin:?}: 更新 塊 {} 脈 {} ほか {}・塊で減らす {} 育てる所 {} 育った {}", v[0], v[1], v[2], v[3], v[4], v[5]);
            });
        }
        true
    }
}

struct Cursor {
    pos: [i32; 3],
    charge: i32,
    update_delay: i32,
    decay_delay: i32,
    facings: Option<u8>,
}

fn sq(v: i32) -> i32 {
    v * v
}

/// Util.shuffle
fn shuffle<T>(v: &mut [T], r: &mut dyn JRand) {
    let mut i = v.len();
    while i > 1 {
        let to = r.next_int(i as i32) as usize;
        v.swap(i - 1, to);
        i -= 1;
    }
}

/// Direction.allShuffled
fn shuffled6(r: &mut dyn JRand) -> [usize; 6] {
    let mut d = [0, 1, 2, 3, 4, 5];
    shuffle(&mut d, r);
    d
}

/// NON_CORNER_NEIGHBOURS（BlockPos.betweenClosed の順: x が先、次に y、最後に z）
fn non_corner() -> Vec<[i32; 3]> {
    let mut v = vec![];
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                if (x == 0 || y == 0 || z == 0) && !(x == 0 && y == 0 && z == 0) {
                    v.push([x, y, z]);
                }
            }
        }
    }
    v
}
