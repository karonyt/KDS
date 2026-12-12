//! レールのつながり（置いたとき・信号が変わったときに、近くのレールと最大 2 本つながる形を決める）。
//! 手本は Java の RailState / BaseRailBlock.updateDir（BDS 1.26.70.3 の振る舞いと tools/use-cmp/rail.py で突き合わせた）。
//!
//! 形（rail_direction）: 0 南北・1 東西・2 東が高い坂・3 西が高い坂・4 北が高い坂・5 南が高い坂・6 南東・7 南西・8 北西・9 北東。
//! パワード・ディテクター・アクティベーターは 0〜5 だけ（曲がらない）。
//!
//! 読み書きは `Access`（ブロックの世界・レッドストーンの世界のどちらからも使う）。書いた所は写しに入り、続けて読むと新しい値が見える。

use super::state::{self, V};
use crate::data::Blocks;
use std::collections::HashMap;

type P = [i32; 3];

pub trait Access {
    fn get(&mut self, p: P) -> u32;
    fn blocks(&self) -> &Blocks;
}

/// レールか（名前で）
pub fn is_rail_name(n: &str) -> bool {
    matches!(n, "rail" | "golden_rail" | "detector_rail" | "activator_rail")
}

/// 書いた所を覚えながら読む
struct Rw<'a> {
    a: &'a mut dyn Access,
    over: HashMap<P, u32>,
    order: Vec<P>,
}

impl Rw<'_> {
    fn get(&mut self, p: P) -> u32 {
        if let Some(&r) = self.over.get(&p) {
            return r;
        }
        self.a.get(p)
    }
    fn set(&mut self, p: P, r: u32) {
        if !self.over.contains_key(&p) {
            self.order.push(p);
        }
        self.over.insert(p, r);
    }
    fn is_rail(&mut self, p: P) -> bool {
        let r = self.get(p);
        is_rail_name(state::short(self.a.blocks(), r))
    }
    fn shape(&mut self, p: P) -> u8 {
        let r = self.get(p);
        state::get_i(self.a.blocks(), r, "rail_direction").unwrap_or(0).clamp(0, 9) as u8
    }
    fn straight(&mut self, p: P) -> bool {
        let r = self.get(p);
        state::short(self.a.blocks(), r) != "rail"
    }
    fn write_shape(&mut self, p: P, shape: u8) {
        let r = self.get(p);
        let r2 = state::set(self.a.blocks(), r, &[("rail_direction", V::I(shape as i32))]);
        if r2 != r {
            self.set(p, r2);
        }
    }
}

fn add(p: P, d: [i32; 3]) -> P {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}
const NO: [i32; 3] = [0, 0, -1];
const SO: [i32; 3] = [0, 0, 1];
const WE: [i32; 3] = [-1, 0, 0];
const EA: [i32; 3] = [1, 0, 0];
const UP: [i32; 3] = [0, 1, 0];

/// その形の 2 つのつながり先（Java の RailState.updateConnections）
fn conns(p: P, shape: u8) -> Vec<P> {
    let u = |d: [i32; 3]| add(add(p, d), UP);
    let h = |d: [i32; 3]| add(p, d);
    match shape {
        0 => vec![h(NO), h(SO)],
        1 => vec![h(WE), h(EA)],
        2 => vec![h(WE), u(EA)],
        3 => vec![u(WE), h(EA)],
        4 => vec![u(NO), h(SO)],
        5 => vec![h(NO), u(SO)],
        6 => vec![h(EA), h(SO)],
        7 => vec![h(WE), h(SO)],
        8 => vec![h(WE), h(NO)],
        _ => vec![h(EA), h(NO)],
    }
}

/// 1 本のレールの、その場の見立て（Java の RailState）
struct St {
    pos: P,
    straight: bool,
    conns: Vec<P>,
}

impl St {
    fn new(w: &mut Rw, pos: P) -> St {
        let straight = w.straight(pos);
        let shape = w.shape(pos);
        St { pos, straight, conns: conns(pos, shape) }
    }
    /// その位置（同じ高さ・1 つ上・1 つ下）のレール
    fn rail_at(w: &mut Rw, p: P) -> Option<St> {
        for q in [p, add(p, UP), add(p, [0, -1, 0])] {
            if w.is_rail(q) {
                return Some(St::new(w, q));
            }
        }
        None
    }
    fn has_conn(&self, p: P) -> bool {
        self.conns.iter().any(|c| c[0] == p[0] && c[2] == p[2])
    }
    fn connects(&self, o: &St) -> bool {
        self.has_conn(o.pos)
    }
    /// つながり先に、こちらへつながり返していないものがあれば外す
    fn remove_soft(&mut self, w: &mut Rw) {
        let me = self.pos;
        let cs = std::mem::take(&mut self.conns);
        for c in cs {
            let keep = match St::rail_at(w, c) {
                Some(o) => o.has_conn(me),
                None => false,
            };
            if keep {
                self.conns.push(c);
            }
        }
    }
    fn can_connect(&self, o: &St) -> bool {
        self.connects(o) || self.conns.len() != 2
    }
    fn neighbor_ok(&self, w: &mut Rw, p: P) -> bool {
        match St::rail_at(w, p) {
            Some(mut o) => {
                o.remove_soft(w);
                o.can_connect(self)
            }
            None => false,
        }
    }
    /// 相手へつなぐ（Java の RailState.connectTo）
    fn connect_to(&mut self, w: &mut Rw, o: &St) {
        self.conns.push(o.pos);
        let p = self.pos;
        let n = self.has_conn(add(p, NO));
        let s = self.has_conn(add(p, SO));
        let we = self.has_conn(add(p, WE));
        let e = self.has_conn(add(p, EA));
        let mut shape: Option<u8> = None;
        if n || s {
            shape = Some(0);
        }
        if we || e {
            shape = Some(1);
        }
        if !self.straight {
            if s && e && !n && !we {
                shape = Some(6);
            }
            if s && we && !n && !e {
                shape = Some(7);
            }
            if n && we && !s && !e {
                shape = Some(8);
            }
            if n && e && !s && !we {
                shape = Some(9);
            }
        }
        shape = Some(ascend(w, p, shape));
        let sh = shape.unwrap_or_else(|| w.shape(p));
        self.conns = conns(p, sh);
        w.write_shape(p, sh);
    }
    /// 形を決めて書く（Java の RailState.place）。always=false なら形が変わったときだけ書いてつなぎ直す
    fn place(mut self, w: &mut Rw, powered: bool, always: bool) {
        let p = self.pos;
        let cur = w.shape(p);
        let n = self.neighbor_ok(w, add(p, NO));
        let s = self.neighbor_ok(w, add(p, SO));
        let we = self.neighbor_ok(w, add(p, WE));
        let e = self.neighbor_ok(w, add(p, EA));
        let ns = n || s;
        let ew = we || e;
        let mut shape: Option<u8> = None;
        if ns && !ew {
            shape = Some(0);
        }
        if ew && !ns {
            shape = Some(1);
        }
        let se = s && e;
        let sw = s && we;
        let ne = n && e;
        let nw = n && we;
        if !self.straight {
            if se && !n && !we {
                shape = Some(6);
            }
            if sw && !n && !e {
                shape = Some(7);
            }
            if nw && !s && !e {
                shape = Some(8);
            }
            if ne && !s && !we {
                shape = Some(9);
            }
        }
        if shape.is_none() {
            // 両方にあれば東西（BDS 1.26.70.3。今の Java のように今の形を残すのではなく、古い Java の RailLogic と同じ）
            if ns {
                shape = Some(0);
            }
            if ew {
                shape = Some(1);
            }
            if !self.straight {
                if powered {
                    if se {
                        shape = Some(6);
                    }
                    if sw {
                        shape = Some(7);
                    }
                    if ne {
                        shape = Some(9);
                    }
                    if nw {
                        shape = Some(8);
                    }
                } else {
                    if nw {
                        shape = Some(8);
                    }
                    if ne {
                        shape = Some(9);
                    }
                    if sw {
                        shape = Some(7);
                    }
                    if se {
                        shape = Some(6);
                    }
                }
            }
        }
        let sh = ascend(w, p, shape);
        self.conns = conns(p, sh);
        if !always && sh == cur {
            return;
        }
        w.write_shape(p, sh);
        let cs = self.conns.clone();
        for c in cs {
            if let Some(mut o) = St::rail_at(w, c) {
                o.remove_soft(w);
                if o.can_connect(&self) {
                    o.connect_to(w, &self);
                }
            }
        }
    }
}

/// 南北・東西なら、上の段にレールがある側へ坂にする。形が無ければ今の形
fn ascend(w: &mut Rw, p: P, shape: Option<u8>) -> u8 {
    let mut sh = shape;
    if sh == Some(0) {
        if w.is_rail(add(add(p, NO), UP)) {
            sh = Some(4);
        }
        if w.is_rail(add(add(p, SO), UP)) {
            sh = Some(5);
        }
    }
    if sh == Some(1) {
        if w.is_rail(add(add(p, EA), UP)) {
            sh = Some(2);
        }
        if w.is_rail(add(add(p, WE), UP)) {
            sh = Some(3);
        }
    }
    sh.unwrap_or_else(|| w.shape(p))
}

/// 置いたレールの形を決め、つながる隣も直す。書く所（位置・新しい番号）を順に返す（Java の BaseRailBlock.updateDir(alwaysPlace=true)）。
pub fn on_place(a: &mut dyn Access, p: P, powered: bool) -> Vec<(P, u32)> {
    run(a, p, powered, true)
}

/// 普通のレールに届く信号が変わったとき: 隣にレールが 3 本以上あれば（T 字・十字）形を決め直す（Java の RailBlock.updateState）。
pub fn on_power(a: &mut dyn Access, p: P, powered: bool) -> Vec<(P, u32)> {
    {
        let mut w = Rw { a, over: HashMap::new(), order: vec![] };
        if !w.is_rail(p) || w.straight(p) {
            return vec![];
        }
        let k = [NO, SO, WE, EA].iter().filter(|d| St::rail_at(&mut w, add(p, **d)).is_some()).count();
        // Java は 3 本のときだけ。BDS 1.26.70.3 は十字（4 本）でも信号で向きが変わる
        if k < 3 {
            return vec![];
        }
    }
    run(a, p, powered, false)
}

fn run(a: &mut dyn Access, p: P, powered: bool, always: bool) -> Vec<(P, u32)> {
    let mut w = Rw { a, over: HashMap::new(), order: vec![] };
    if !w.is_rail(p) {
        return vec![];
    }
    let st = St::new(&mut w, p);
    st.place(&mut w, powered, always);
    let Rw { over, order, .. } = w;
    order.into_iter().map(|q| (q, over[&q])).collect()
}

/// 置いたとき（つなぐ前）の形: 置く人の向きによらず南北（BDS 1.26.70.3 で 12 の向きを測った。Java は東西を向くと東西）
pub const INITIAL_SHAPE: i32 = 0;
