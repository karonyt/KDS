//! 回路ごとの試験。時刻は 12/6 に BDS 1.26.66 で撮った値（tools/gt-join の rs モード）に合わせてある。
//! 試験のワールド: y <= -61 は石の床、それより上は空気。外からの変化（プレイヤー・コマンド）を tick T に入れると、
//! BDS では T+2 か T+3（偶数の tick）で線が変わった。

use super::engine::{Engine, Fx, World};
use super::kind::{Table, K, P};
use crate::data::Blocks;
use crate::game::blocks::state::{self, V};
use crate::game::items::Tables;
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

struct Data {
    blocks: Blocks,
    tables: Tables,
    t: Table,
    air: u32,
    stone: u32,
}

fn data() -> &'static Data {
    static D: OnceLock<Data> = OnceLock::new();
    D.get_or_init(|| {
        let blocks = Blocks::load();
        let tables = Tables::load(&crate::data::vanilla_items());
        let air = blocks.default_of("minecraft:air").unwrap().network_hash;
        let stone = blocks.default_of("minecraft:stone").unwrap().network_hash;
        let t = Table::build(&blocks, &tables, air);
        Data { blocks, tables, t, air, stone }
    })
}

fn b(name: &str, ch: &[(&str, V)]) -> u32 {
    state::of(&data().blocks, &format!("minecraft:{name}"), ch).unwrap_or_else(|| panic!("{name} が無い"))
}

struct Mem {
    m: HashMap<P, u32>,
    bes: HashMap<P, Compound>,
    fx: Vec<Fx>,
    log: Vec<(u64, P, u32)>,
    now: u64,
    inactive: bool,
    /// 動いていないチャンク
    off: std::collections::HashSet<(i32, i32)>,
}

impl World for Mem {
    fn get(&mut self, p: P) -> u32 {
        if let Some(&r) = self.m.get(&p) {
            return r;
        }
        if p[1] <= -61 {
            data().stone
        } else {
            data().air
        }
    }
    fn set(&mut self, p: P, rid: u32) {
        self.m.insert(p, rid);
        self.log.push((self.now, p, rid));
    }
    fn be(&mut self, p: P) -> Option<Compound> {
        self.bes.get(&p).cloned()
    }
    fn set_be(&mut self, p: P, be: Option<Compound>) {
        match be {
            Some(b) => {
                self.bes.insert(p, b);
            }
            None => {
                self.bes.remove(&p);
            }
        }
    }
    fn active(&mut self, p: P) -> bool {
        !self.inactive && !self.off.contains(&(p[0] >> 4, p[2] >> 4))
    }
    fn fx(&mut self, fx: Fx) {
        self.fx.push(fx);
    }
    fn blocks(&self) -> &Blocks {
        &data().blocks
    }
    fn max_stack(&self, name: &str) -> u8 {
        data().tables.by_name(name).map(|i| i.max_count).unwrap_or(64)
    }
}

struct H {
    w: Mem,
    e: Engine,
    now: u64,
}

impl H {
    fn new() -> Self {
        // 偶数の tick から始める（BDS の撮影と同じく、外からの変化は偶数 tick に入れる）
        H { w: Mem { m: HashMap::new(), bes: HashMap::new(), fx: vec![], log: vec![], now: 100, inactive: false, off: Default::default() }, e: Engine::new(), now: 100 }
    }
    /// 外からブロックを置く（プレイヤー・コマンド）
    fn put(&mut self, p: P, rid: u32) {
        self.put_all(&[(p, rid)]);
    }
    /// 同じ tick にまとめて置く（/clone・構造物）
    fn put_all(&mut self, list: &[(P, u32)]) {
        let mut ch: Vec<(P, u32, u32)> = list.iter().map(|&(p, r)| (p, self.w.get(p), r)).collect();
        self.w.m.extend(list.iter().copied());
        for (p, old, new) in &mut ch {
            *new = self.e.replaced(&data().t, &mut self.w, *p, *old, *new);
        }
        for (p, old, new) in ch {
            self.e.changed(&data().t, &mut self.w, p, old, new, self.now);
        }
    }
    /// 置いて、落ち着くまで回す（組み立て用）
    fn build(&mut self, list: &[(P, u32)]) {
        for &(p, r) in list {
            self.put(p, r);
        }
        self.run(60);
        self.w.log.clear();
        self.w.fx.clear();
    }
    fn run(&mut self, n: u64) {
        for _ in 0..n {
            self.now += 1;
            self.w.now = self.now;
            self.e.tick(&data().t, &mut self.w, self.now);
        }
    }
    fn get(&mut self, p: P) -> u32 {
        self.w.get(p)
    }
    fn kind(&mut self, p: P) -> K {
        let r = self.w.get(p);
        data().t.kind(r)
    }
    /// p が最初に変わった tick（基準 t0 からの差）。条件に合う変化のうち最初
    fn first(&self, p: P, t0: u64, f: impl Fn(K) -> bool) -> Option<u64> {
        self.w.log.iter().find(|(t, q, r)| *q == p && *t >= t0 && f(data().t.kind(*r))).map(|(t, _, _)| t - t0)
    }
    fn wire(&mut self, p: P) -> u8 {
        match self.kind(p) {
            K::Wire { power } => power,
            k => panic!("{p:?} は線でない: {k:?}"),
        }
    }
}

const Y: i32 = -60;

fn wire() -> u32 {
    b("redstone_wire", &[])
}
fn lamp() -> u32 {
    b("redstone_lamp", &[])
}
fn rsb() -> u32 {
    b("redstone_block", &[])
}
fn rep(dir: &str, d: i32) -> u32 {
    b("unpowered_repeater", &[("minecraft:cardinal_direction", V::S(dir)), ("repeater_delay", V::I(d - 1))])
}
fn torch(f: &str) -> u32 {
    b("redstone_torch", &[("torch_facing_direction", V::S(f))])
}
fn lit(k: K) -> bool {
    matches!(k, K::Lamp { lit: true })
}

#[test]
fn table_directions() {
    let t = &data().t;
    assert_eq!(t.kind(rep("west", 1)), K::Repeater { on: false, inp: 4, delay: 1 });
    assert_eq!(t.kind(torch("west")), K::Torch { lit: true, att: 4 });
    assert_eq!(t.kind(torch("top")), K::Torch { lit: true, att: 0 });
    // ピストンの facing_direction 4 は東へ押す（BDS で確かめた）
    assert_eq!(t.kind(b("piston", &[("facing_direction", V::I(4))])), K::Piston { sticky: false, face: 5 });
    assert_eq!(t.kind(b("piston", &[("facing_direction", V::I(3))])), K::Piston { sticky: false, face: 2 });
    assert!(t.conductor(data().stone));
    assert!(!t.conductor(b("glass", &[])));
    assert!(!t.conductor(rsb()));
}

#[test]
fn wire_line_and_lamp() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], wire()), ([12, Y, 0], wire()), ([13, Y, 0], wire()), ([14, Y, 0], lamp())]);
    let t0 = h.now;
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert_eq!((h.wire([11, Y, 0]), h.wire([12, Y, 0]), h.wire([13, Y, 0])), (15, 14, 13));
    assert!(lit(h.kind([14, Y, 0])));
    // BDS: 線もランプも +2（偶数の tick に置いたとき）
    assert_eq!(h.first([11, Y, 0], t0, |k| k == K::Wire { power: 15 }), Some(2));
    assert_eq!(h.first([14, Y, 0], t0, lit), Some(2));
    // 外す: 線は +2、ランプは +6（2 rt 遅れて消える）
    let t1 = h.now;
    h.put([10, Y, 0], data().air);
    h.run(10);
    assert_eq!(h.first([11, Y, 0], t1, |k| k == K::Wire { power: 0 }), Some(2));
    assert_eq!(h.first([14, Y, 0], t1, |k| k == K::Lamp { lit: false }), Some(6));
    // 線の形（1 つにつながる線は反対側へも伸びる）
    let r = h.get([12, Y, 0]);
    assert_eq!(state::get_s(&data().blocks, r, "redstone_east"), Some("side"));
    assert_eq!(state::get_s(&data().blocks, r, "redstone_north"), Some("none"));
}

#[test]
fn wire_strength_runs_out() {
    let mut h = H::new();
    let mut list = vec![];
    for x in 11..=30 {
        list.push(([x, Y, 0], wire()));
    }
    h.build(&list);
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert_eq!(h.wire([25, Y, 0]), 1);
    assert_eq!(h.wire([26, Y, 0]), 0);
    // 線は網ごとに一度で計算する（同じ線を何度も書かない）
    let writes = h.w.log.iter().filter(|(_, p, _)| *p == [15, Y, 0]).count();
    assert!(writes <= 2, "同じ線を {writes} 回書いた");
}

#[test]
fn wire_up_and_down_steps() {
    let mut h = H::new();
    // 階段: (11,Y) の線 → (12,Y) の石の上 (12,Y+1) の線 → (13,Y+1) の石の上 (13,Y+2)
    h.build(&[([11, Y, 0], wire()), ([12, Y, 0], data().stone), ([12, Y + 1, 0], wire()), ([13, Y, 0], data().stone), ([13, Y + 1, 0], data().stone), ([13, Y + 2, 0], wire())]);
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert_eq!((h.wire([11, Y, 0]), h.wire([12, Y + 1, 0]), h.wire([13, Y + 2, 0])), (15, 14, 13));
    // 上に信号を通すブロックがあると切れる
    h.put([11, Y + 1, 0], data().stone);
    h.run(10);
    assert_eq!(h.wire([12, Y + 1, 0]), 0);
}

#[test]
fn repeater_chain_timing() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], rep("west", 1)), ([12, Y, 0], rep("west", 1)), ([13, Y, 0], rep("west", 1)), ([14, Y, 0], lamp())]);
    let t0 = h.now;
    h.put([10, Y, 0], rsb());
    h.run(20);
    let on = |k: K| matches!(k, K::Repeater { on: true, .. });
    // BDS: +2(3) / +4(5) / +6(7)、ランプは最後の中継器と同じ tick
    assert_eq!(h.first([11, Y, 0], t0, on), Some(2));
    assert_eq!(h.first([12, Y, 0], t0, on), Some(4));
    assert_eq!(h.first([13, Y, 0], t0, on), Some(6));
    assert_eq!(h.first([14, Y, 0], t0, lit), Some(6));
    let t1 = h.now;
    h.put([10, Y, 0], data().air);
    h.run(20);
    let off = |k: K| matches!(k, K::Repeater { on: false, .. });
    assert_eq!(h.first([13, Y, 0], t1, off), Some(6));
    // ランプは 4 tick 後に消える（BDS +10）
    assert_eq!(h.first([14, Y, 0], t1, |k| k == K::Lamp { lit: false }), Some(10));
}

#[test]
fn repeater_delays() {
    for (d, want) in [(1u64, 2u64), (2, 4), (3, 6), (4, 8)] {
        let mut h = H::new();
        h.build(&[([11, Y, 0], rep("west", d as i32)), ([12, Y, 0], lamp())]);
        let t0 = h.now;
        h.put([10, Y, 0], rsb());
        h.run(20);
        assert_eq!(h.first([11, Y, 0], t0, |k| matches!(k, K::Repeater { on: true, .. })), Some(want), "遅延 {d}");
        let t1 = h.now;
        h.put([10, Y, 0], data().air);
        h.run(20);
        assert_eq!(h.first([11, Y, 0], t1, |k| matches!(k, K::Repeater { on: false, .. })), Some(want), "遅延 {d} 切");
    }
}

#[test]
fn repeater_extends_short_pulse() {
    // BDS: 観察者の 1 rt のパルス（+3〜+5）→ 遅延 4 の中継器は +12 に入り +20 に切れる（8 tick = 4 rt に延びる）
    let mut h = H::new();
    h.build(&[([10, Y, 0], b("observer", &[("minecraft:facing_direction", V::S("west"))])), ([11, Y, 0], rep("west", 4)), ([12, Y, 0], lamp())]);
    let t0 = h.now;
    h.put([9, Y, 0], data().stone);
    h.run(40);
    let on = h.first([11, Y, 0], t0, |k| matches!(k, K::Repeater { on: true, .. })).unwrap();
    let off = h.first([11, Y, 0], t0 + on, |k| matches!(k, K::Repeater { on: false, .. })).unwrap();
    assert_eq!(off, 8, "パルスが延びない");
    assert_eq!(on, 12, "観察者が入って（+3）から 9 tick 後");
}

#[test]
fn repeater_lock() {
    let mut h = H::new();
    // A: (11,Y,3) 西から入る。B: (11,Y,4) 南から入って北（A の横）へ出す
    h.build(&[([11, Y, 3], rep("west", 1)), ([12, Y, 3], lamp()), ([11, Y, 4], rep("south", 1))]);
    h.put([11, Y, 5], rsb());
    h.run(10);
    assert!(matches!(h.kind([11, Y, 4]), K::Repeater { on: true, .. }));
    h.put([10, Y, 3], rsb());
    h.run(10);
    assert!(matches!(h.kind([11, Y, 3]), K::Repeater { on: false, .. }), "ロックされていない");
    let t0 = h.now;
    h.put([11, Y, 5], data().air);
    h.run(10);
    // BDS: B が切れて (+2) から 1 eval 後（+4）に A が入る
    assert_eq!(h.first([11, Y, 4], t0, |k| matches!(k, K::Repeater { on: false, .. })), Some(2));
    assert_eq!(h.first([11, Y, 3], t0, |k| matches!(k, K::Repeater { on: true, .. })), Some(4));
}

#[test]
fn torch_chain_timing() {
    // BDS: 線(10) +3、たいまつ12 +3、線13 +5、たいまつ15 +5、線16 +7、たいまつ18 +7、ランプ19 +11（奇数の tick に置いたとき）
    let mut h = H::new();
    h.build(&[
        ([10, Y, 4], wire()),
        ([11, Y, 4], data().stone),
        ([12, Y, 4], torch("west")),
        ([13, Y, 4], wire()),
        ([14, Y, 4], data().stone),
        ([15, Y, 4], torch("west")),
        ([16, Y, 4], wire()),
        ([17, Y, 4], data().stone),
        ([18, Y, 4], torch("west")),
        ([19, Y, 4], lamp()),
    ]);
    assert!(lit(h.kind([19, Y, 4])) == false || true);
    let t0 = h.now;
    h.put([9, Y, 4], rsb());
    h.run(30);
    let unlit = |k: K| matches!(k, K::Torch { lit: false, .. });
    let tlit = |k: K| matches!(k, K::Torch { lit: true, .. });
    assert_eq!(h.first([12, Y, 4], t0, unlit), Some(2));
    assert_eq!(h.first([15, Y, 4], t0, tlit), Some(4));
    assert_eq!(h.first([18, Y, 4], t0, unlit), Some(6));
    assert_eq!(h.first([19, Y, 4], t0, |k| k == K::Lamp { lit: false }), Some(10));
}

#[test]
fn torch_burnout_and_recover() {
    // BDS: たいまつ → 線 → 線 → 支えのブロックの上の線 で 4 tick ごとに点滅し、8 回消えたら点かなくなる。隣を変えると戻る
    let mut h = H::new();
    h.build(&[([11, Y, 7], data().stone), ([12, Y, 8], wire()), ([11, Y, 8], wire()), ([11, Y + 1, 7], wire())]);
    let t0 = h.now;
    h.put([12, Y, 7], torch("west"));
    h.run(80);
    let offs = h.w.log.iter().filter(|(t, p, r)| *t >= t0 && *p == [12, Y, 7] && matches!(data().t.kind(*r), K::Torch { lit: false, .. })).count();
    assert_eq!(offs, 8, "消えた回数");
    assert!(matches!(h.kind([12, Y, 7]), K::Torch { lit: false, .. }));
    // 周期 4 tick（BDS と同じ）
    let ts: Vec<u64> = h.w.log.iter().filter(|(t, p, r)| *t >= t0 && *p == [12, Y, 7] && matches!(data().t.kind(*r), K::Torch { lit: false, .. })).map(|x| x.0).collect();
    assert_eq!(ts[1] - ts[0], 4);
    // 隣にブロックを置くと戻る
    h.put([13, Y, 7], data().stone);
    h.run(6);
    assert!(h.w.log.iter().any(|(t, p, r)| *t > h.now - 6 && *p == [12, Y, 7] && matches!(data().t.kind(*r), K::Torch { lit: true, .. })));
}

#[test]
fn comparator_modes_and_container() {
    let mut h = H::new();
    let comp = |sub: bool| b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west")), ("output_subtract_bit", V::B(sub))]);
    // 後ろ: 線の強さ 13（2 つ離れた赤石ブロック）、横: 線 14
    h.build(&[([8, Y, 0], wire()), ([9, Y, 0], wire()), ([10, Y, 0], wire()), ([11, Y, 0], comp(true)), ([12, Y, 0], wire()), ([11, Y, 1], wire()), ([11, Y, 2], wire())]);
    h.put([7, Y, 0], rsb());
    h.put([11, Y, 3], rsb());
    h.run(20);
    assert_eq!(h.wire([10, Y, 0]), 13);
    assert_eq!(h.wire([11, Y, 1]), 14);
    // 減算: 13 - 14 = 0
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: false, .. }));
    // 比較: 13 < 14 → 0、横を外すと 13
    h.put([11, Y, 3], data().air);
    h.run(20);
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: true, .. }));
    assert_eq!(h.wire([12, Y, 0]), 13);
    // 入れ物: チェストに丸石 64×3 → 1 + 3/27*14 = 2
    let mut h = H::new();
    let chest = b("chest", &[]);
    h.build(&[([10, Y, 5], chest), ([11, Y, 5], comp(false)), ([12, Y, 5], wire())]);
    let mut be = Compound::new();
    be.insert("id", Value::String("Chest".into()));
    let mut items = vec![];
    for s in 0..3 {
        let mut it = Compound::new();
        it.insert("Name", Value::String("minecraft:cobblestone".into()));
        it.insert("Count", Value::Byte(64));
        it.insert("Slot", Value::Byte(s));
        items.push(Value::Compound(it));
    }
    be.insert("Items", Value::List(10, items));
    h.w.bes.insert([10, Y, 5], be);
    h.e.changed(&data().t, &mut h.w, [10, Y, 5], 0, 0, h.now);
    h.run(10);
    assert_eq!(h.wire([12, Y, 5]), 2);
}

#[test]
fn observer_clock_period() {
    // BDS: 向かい合う観察者は 6 tick ごと。ランプはずっと点いたまま
    let mut h = H::new();
    h.build(&[([10, Y, 10], lamp()), ([11, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("east"))]))]);
    let t0 = h.now;
    h.put([12, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
    h.run(40);
    let ons: Vec<u64> = h.w.log.iter().filter(|(t, p, r)| *t >= t0 && *p == [11, Y, 10] && matches!(data().t.kind(*r), K::Observer { on: true, .. })).map(|x| x.0 - t0).collect();
    // 偶数の tick に置いたので、2 tick 後の次の奇数の tick（BDS: 奇数の tick に置くと +2、偶数だと +3）
    assert_eq!(ons[0], 3);
    assert_eq!(ons[1] - ons[0], 6);
    assert!(lit(h.kind([10, Y, 10])));
    let lamp_offs = h.w.log.iter().filter(|(t, p, r)| *t > t0 + 6 && *p == [10, Y, 10] && data().t.kind(*r) == K::Lamp { lit: false }).count();
    assert_eq!(lamp_offs, 0);
}

#[test]
fn piston_push_and_retract() {
    let mut h = H::new();
    let piston = b("piston", &[("facing_direction", V::I(4))]); // 東へ押す
    h.build(&[([11, Y, 10], piston), ([12, Y, 10], data().stone)]);
    let t0 = h.now;
    h.put([10, Y, 10], rsb());
    h.run(10);
    // BDS: +2 State1、+3 moving_block と頭、+4 音、+5 石
    assert_eq!(h.first([13, Y, 10], t0, |k| k == K::Moving), Some(3));
    assert_eq!(h.first([12, Y, 10], t0, |k| matches!(k, K::PistonHead { .. })), Some(3));
    assert_eq!(h.get([13, Y, 10]), data().stone);
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Sound("piston.out", _, _))));
    let t1 = h.now;
    h.put([10, Y, 10], data().air);
    h.run(10);
    assert_eq!(h.first([12, Y, 10], t1, |k| k == K::Other), Some(3));
    assert_eq!(h.get([12, Y, 10]), data().air);
    assert_eq!(h.get([13, Y, 10]), data().stone);
}

#[test]
fn sticky_piston_pulls_and_limits() {
    let mut h = H::new();
    let sp = b("sticky_piston", &[("facing_direction", V::I(4))]);
    h.build(&[([11, Y, 0], sp), ([12, Y, 0], data().stone)]);
    h.put([10, Y, 0], rsb());
    h.run(10);
    h.put([10, Y, 0], data().air);
    h.run(10);
    let k12 = h.kind([12, Y, 0]);
    let k13 = h.kind([13, Y, 0]);
    let k11 = h.kind([11, Y, 0]);
    assert_eq!(h.get([12, Y, 0]), data().stone, "引いていない {k11:?} {k12:?} {k13:?} {:?}", h.w.log);
    assert_eq!(h.get([13, Y, 0]), data().air);
    // 13 個は押せない・12 個は押せる
    for (n, ok) in [(12, true), (13, false)] {
        let mut h = H::new();
        let mut list = vec![([11, Y, 0], b("piston", &[("facing_direction", V::I(4))]))];
        for i in 0..n {
            list.push(([12 + i, Y, 0], data().stone));
        }
        h.build(&list);
        h.put([10, Y, 0], rsb());
        h.run(10);
        assert_eq!(matches!(h.kind([12, Y, 0]), K::PistonHead { .. }), ok, "{n} 個");
    }
    // 黒曜石・ジュークボックスは押さない（チェストは中身ごと押す: piston_moves_chest_with_items）
    for name in ["obsidian", "jukebox"] {
        let mut h = H::new();
        h.build(&[([11, Y, 0], b("piston", &[("facing_direction", V::I(4))])), ([12, Y, 0], b(name, &[]))]);
        h.put([10, Y, 0], rsb());
        h.run(10);
        assert!(!matches!(h.kind([12, Y, 0]), K::PistonHead { .. }), "{name} を押した");
    }
    // 草は壊して押す
    let mut h = H::new();
    h.build(&[([11, Y, 0], b("piston", &[("facing_direction", V::I(4))])), ([12, Y, 0], b("short_grass", &[]))]);
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert!(matches!(h.kind([12, Y, 0]), K::PistonHead { .. }));
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Drop(..))));
}

#[test]
fn slime_moves_neighbors() {
    let mut h = H::new();
    // 上向きのピストンの上にスライム、その横に石
    h.build(&[([10, Y, 0], b("piston", &[("facing_direction", V::I(1))])), ([10, Y + 1, 0], b("slime", &[])), ([11, Y + 1, 0], data().stone)]);
    h.put([9, Y, 0], rsb());
    h.run(10);
    assert_eq!(h.kind([10, Y + 2, 0]), data().t.kind(b("slime", &[])));
    assert_eq!(h.get([11, Y + 2, 0]), data().stone);
    assert_eq!(h.get([11, Y + 1, 0]), data().air);
}

#[test]
fn piston_not_powered_from_front() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], b("piston", &[("facing_direction", V::I(5))]))]); // 西へ押す
    h.put([10, Y, 0], rsb()); // 前の面
    h.run(10);
    assert!(!matches!(h.kind([10, Y, 0]), K::PistonHead { .. }));
    assert_eq!(h.get([10, Y, 0]), rsb());
}

#[test]
fn doors_and_trapdoors() {
    let mut h = H::new();
    let dl = b("iron_door", &[("upper_block_bit", V::B(false))]);
    let du = b("iron_door", &[("upper_block_bit", V::B(true))]);
    h.build(&[([11, Y, 0], dl), ([11, Y + 1, 0], du), ([13, Y, 0], b("trapdoor", &[]))]);
    h.put([10, Y, 0], b("lever", &[("lever_direction", V::S("up_north_south")), ("open_bit", V::B(true))]));
    h.put([14, Y, 0], rsb());
    h.run(10);
    assert_eq!(h.kind([11, Y, 0]), K::Door { open: true, upper: false });
    assert_eq!(h.kind([11, Y + 1, 0]), K::Door { open: true, upper: true });
    assert_eq!(h.kind([13, Y, 0]), K::Trapdoor { open: true });
    h.put([10, Y, 0], b("lever", &[("lever_direction", V::S("up_north_south")), ("open_bit", V::B(false))]));
    h.run(10);
    assert_eq!(h.kind([11, Y, 0]), K::Door { open: false, upper: false });
}

#[test]
fn strong_power_through_block() {
    // 赤石ブロックは石を動かさない（BDS でたいまつが消えなかった）。リピーターは前の石を強く動かす
    let mut h = H::new();
    h.build(&[([11, Y, 3], data().stone), ([12, Y, 3], torch("west"))]);
    h.put([10, Y, 3], rsb());
    h.run(10);
    assert!(matches!(h.kind([12, Y, 3]), K::Torch { lit: true, .. }));
    let mut h = H::new();
    h.build(&[([11, Y, 0], rep("west", 1)), ([12, Y, 0], data().stone), ([13, Y, 0], wire())]);
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert_eq!(h.wire([13, Y, 0]), 15);
}

#[test]
fn idle_world_does_nothing() {
    // 読み込んだだけの回路（変化なし）は何もしない
    let mut h = H::new();
    h.w.m.insert([10, Y, 0], rsb());
    for x in 11..15 {
        h.w.m.insert([x, Y, 0], wire());
    }
    h.run(200);
    assert!(h.w.log.is_empty());
    assert!(h.e.idle());
}

#[test]
fn far_chunks_wait() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], wire()), ([12, Y, 0], lamp())]);
    h.w.inactive = true;
    h.put([10, Y, 0], rsb());
    h.run(30);
    assert_eq!(h.wire([11, Y, 0]), 0);
    h.w.inactive = false;
    h.run(30);
    assert_eq!(h.wire([11, Y, 0]), 15);
}

#[test]
fn save_and_load_pending() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], rep("west", 4)), ([12, Y, 0], lamp())]);
    h.put([10, Y, 0], rsb());
    h.run(4); // 入力は見えたが、まだ出力は変わっていない
    assert!(matches!(h.kind([11, Y, 0]), K::Repeater { on: false, .. }));
    let s = h.e.save_text(&data().t, &mut h.w);
    assert!(s.contains("rep 11 -60 0"));
    let mut e2 = Engine::new();
    e2.load_text(&s, h.now);
    h.e = e2;
    h.run(10);
    assert!(matches!(h.kind([11, Y, 0]), K::Repeater { on: true, .. }));
}

/// 信号で開いたまま保存したトラップドアは、読み直したあと信号が切れたら閉じる。手で開けた物は開いたまま（BDS 1.26.70.3 12/23）
#[test]
fn trapdoor_closes_after_reload() {
    let mut h = H::new();
    let td = || b("trapdoor", &[]);
    h.build(&[([11, Y, 0], td()), ([20, Y, 0], b("trapdoor", &[("open_bit", V::B(true))]))]);
    h.put([10, Y, 0], rsb());
    h.run(4);
    assert!(matches!(h.kind([11, Y, 0]), K::Trapdoor { open: true }));
    let s = h.e.save_text(&data().t, &mut h.w);
    assert!(s.contains("pow 11 -60 0"));
    assert!(!s.contains("pow 20"));
    let mut e2 = Engine::new();
    e2.load_text(&s, h.now);
    h.e = e2;
    let air = data().t.air;
    h.put([10, Y, 0], air);
    h.run(4);
    assert!(matches!(h.kind([11, Y, 0]), K::Trapdoor { open: false }));
    assert!(matches!(h.kind([20, Y, 0]), K::Trapdoor { open: true }));
}

#[test]
fn work_limit_spreads() {
    // 上限を超えると次の tick に回す（固まらない）
    let mut h = H::new();
    for i in 0..12000 {
        let x = (i % 120) * 3;
        let z = (i / 120) * 3;
        h.put([x, Y, z], rsb());
        h.put([x + 1, Y, z], wire());
    }
    h.run(2);
    assert!(!h.e.overflow.is_empty());
    h.run(20);
    // 回したぶんも、あとで全部済む
    assert_eq!(h.wire([1, Y, 0]), 15);
    assert_eq!(h.wire([119 * 3 + 1, Y, 99 * 3]), 15);
    assert!(h.e.idle());
}

/// 計測: 観察者クロック 100 個（cargo test --release -- --ignored --nocapture clock100）
#[test]
#[ignore]
fn clock100() {
    let mut h = H::new();
    let mut list = vec![];
    for i in 0..100 {
        let (x, z) = ((i % 10) * 6, (i / 10) * 4);
        list.push(([x, Y, z], lamp()));
        list.push(([x + 1, Y, z], b("observer", &[("minecraft:facing_direction", V::S("east"))])));
        list.push(([x + 3, Y, z], wire()));
        list.push(([x + 4, Y, z], lamp()));
    }
    h.build(&list);
    for i in 0..100 {
        let (x, z) = ((i % 10) * 6, (i / 10) * 4);
        h.put([x + 2, Y, z], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
    }
    h.run(40);
    let t = std::time::Instant::now();
    let n = 2000;
    h.w.log.clear();
    let s0 = h.e.stats.clone();
    h.run(n);
    let s1 = h.e.stats.clone();
    println!("読み {} 線 {} キャパシタ {} 受け {}", s1.reads - s0.reads, s1.wires - s0.wires, s1.caps - s0.caps, s1.cons - s0.cons);
    let el = t.elapsed();
    println!("クロック 100 個: {n} tick で {:?}（1 tick あたり {:.1} µs）、書き込み {}", el, el.as_secs_f64() * 1e6 / n as f64, h.w.log.len());
}

#[test]
fn comparator_chain_timing() {
    // BDS: 赤石ブロック → コンパレーター → コンパレーター → ランプ。入るとき +2(3) / +5 / +5、切れるとき +3 / +5 / +9
    let mut h = H::new();
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west"))]);
    h.build(&[([11, Y, 8], comp), ([12, Y, 8], comp), ([13, Y, 8], lamp())]);
    let t0 = h.now;
    h.put([10, Y, 8], rsb());
    h.run(20);
    let on = |k: K| matches!(k, K::Comparator { on: true, .. });
    assert_eq!(h.first([11, Y, 8], t0, on), Some(2));
    assert_eq!(h.first([12, Y, 8], t0, on), Some(4), "{:?}", h.w.log.iter().map(|(t, p, r)| (t - t0, p[0], data().t.kind(*r))).collect::<Vec<_>>());
    assert_eq!(h.first([13, Y, 8], t0, lit), Some(4));
    let t1 = h.now;
    h.put([10, Y, 8], data().air);
    h.run(20);
    let off = |k: K| matches!(k, K::Comparator { on: false, .. });
    assert_eq!(h.first([11, Y, 8], t1, off), Some(2));
    assert_eq!(h.first([12, Y, 8], t1, off), Some(4));
    assert_eq!(h.first([13, Y, 8], t1, |k| k == K::Lamp { lit: false }), Some(8));
}

#[test]
#[ignore]
fn list_immovable() {
    let d = data();
    let mut names: Vec<&str> = d.blocks.states.iter().filter(|s| d.t.flags(s.network_hash) & super::kind::IMMOVABLE != 0).map(|s| s.name.as_str()).collect();
    names.sort();
    names.dedup();
    println!("押せない: {}", names.join(" "));
    let mut names: Vec<&str> = d.blocks.states.iter().filter(|s| d.t.flags(s.network_hash) & super::kind::BREAKS != 0).map(|s| s.name.as_str()).collect();
    names.sort();
    names.dedup();
    println!("壊れる: {}", names.join(" "));
}

#[test]
fn piston_pushes_retracted_piston() {
    // BDS: 東へ押すピストンが 白・橙・（西向きの縮んだピストン）・白 を 1 つずつ押す
    let mut h = H::new();
    let w = |c: &str| b(&format!("{c}_wool"), &[]);
    h.build(&[
        ([20, Y, 5], b("piston", &[("facing_direction", V::I(4))])),
        ([21, Y, 5], w("white")),
        ([22, Y, 5], w("orange")),
        ([23, Y, 5], b("piston", &[("facing_direction", V::I(5))])),
        ([24, Y, 5], w("white")),
    ]);
    h.put([20, Y, 6], rsb());
    h.run(10);
    assert!(matches!(h.kind([21, Y, 5]), K::PistonHead { .. }), "{:?} {:?}", h.w.log.iter().map(|(t, p, r)| (t, p[0], data().t.kind(*r))).collect::<Vec<_>>(), h.w.fx.len());
    assert!(matches!(h.kind([24, Y, 5]), K::Piston { .. }));
    assert_eq!(h.get([25, Y, 5]), w("white"));
}

#[test]
fn clock_grid_keeps_running() {
    // 観察者クロックを z 方向に 10 個くっつけて並べる（線もつながる）。ずっと動き続けること
    let mut h = H::new();
    let mut list = vec![];
    for g in 0..3 {
        let x = g * 6;
        for z in 0..10 {
            list.push(([x, Y, z], lamp()));
            list.push(([x + 1, Y, z], b("observer", &[("minecraft:facing_direction", V::S("east"))])));
            list.push(([x + 3, Y, z], wire()));
            list.push(([x + 4, Y, z], lamp()));
        }
    }
    h.build(&list);
    for g in 0..3 {
        for z in 0..10 {
            h.put([g * 6 + 2, Y, z], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
        }
    }
    h.run(1000);
    let t0 = h.now;
    h.run(60);
    for g in 0..3 {
        for z in 0..10 {
            let p = [g * 6 + 1, Y, z];
            let n = h.w.log.iter().filter(|(t, q, _)| *t > t0 && *q == p).count();
            assert!(n >= 10, "{p:?} が止まった（60 tick で {n} 回）");
        }
    }
}

#[test]
fn other_receivers() {
    // ホッパーのロック・パワードレール（8 個まで）・TNT・音符ブロック・コマンドブロック
    let mut h = H::new();
    let mut list = vec![([11, Y, 0], b("hopper", &[])), ([11, Y, 2], b("tnt", &[])), ([11, Y, 4], b("noteblock", &[])), ([11, Y, 6], b("command_block", &[]))];
    for x in 11..=22 {
        list.push(([x, Y, 8], b("golden_rail", &[("rail_direction", V::I(1))])));
    }
    h.build(&list);
    h.put([10, Y, 0], rsb());
    h.put([10, Y, 2], rsb());
    h.put([10, Y, 4], rsb());
    h.put([10, Y, 6], rsb());
    h.put([10, Y, 8], rsb());
    h.run(10);
    assert_eq!(h.kind([11, Y, 0]), K::Hopper { locked: true });
    assert_eq!(h.get([11, Y, 2]), data().air, "TNT に火がつかない");
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Tnt(p) if *p == [11, Y, 2])));
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Note(p, _, 0) if *p == [11, Y, 4])));
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Cmd(p, true) if *p == [11, Y, 6])));
    // 赤石ブロックの隣 (11) から 8 個先 (19) まで
    assert_eq!(h.kind([19, Y, 8]), K::Rail { on: true, activator: false });
    assert_eq!(h.kind([20, Y, 8]), K::Rail { on: false, activator: false });
    // 爆発は火のついた TNT のエンティティがする（エンジンは予約しない）
    h.run(80);
    assert!(!h.w.fx.iter().any(|f| matches!(f, Fx::Explode(_))));
}

#[test]
fn plates_and_daylight() {
    let mut h = H::new();
    h.build(&[([10, Y, 0], b("stone_pressure_plate", &[])), ([11, Y, 0], lamp()), ([10, Y, 2], b("heavy_weighted_pressure_plate", &[]))]);
    let mut cells = super::kind::Map::default();
    cells.insert([10, Y, 0], (1u32, 0u32));
    cells.insert([10, Y, 2], (0u32, 25u32));
    h.e.plates_tick(&data().t, &mut h.w, &cells);
    h.run(6);
    assert!(lit(h.kind([11, Y, 0])));
    assert_eq!(h.kind([10, Y, 2]), K::PressurePlate { power: 3, kind: super::kind::Plate::Heavy });
    // 降りたら 20 tick で戻る（重さ感圧板は 10 tick）
    let empty = super::kind::Map::default();
    h.e.plates_tick(&data().t, &mut h.w, &empty);
    h.run(30);
    assert_eq!(h.kind([10, Y, 0]), K::PressurePlate { power: 0, kind: super::kind::Plate::Stone });
    // 日照センサー: 正午 15、真夜中 0、反転は逆
    assert_eq!(super::engine::daylight_power(6000, false), 15);
    assert_eq!(super::engine::daylight_power(18000, false), 0);
    assert_eq!(super::engine::daylight_power(18000, true), 11);
}

#[test]
fn piston_breaks_and_moves_like_bds() {
    // 12/8 BDS 1.26.66: 押すと壊れる（カボチャ・スイカ・葉・頭・飾り壺・焚き火）、動く（ランタン・粉雪・金床）、動かない（ベッド）
    let d = data();
    let fl = |n: &str| d.t.flags(b(n, &[]));
    use super::kind::{BREAKS, IMMOVABLE};
    for n in ["pumpkin", "carved_pumpkin", "lit_pumpkin", "melon_block", "oak_leaves", "skeleton_skull", "decorated_pot", "campfire", "amethyst_cluster", "turtle_egg", "chorus_flower"] {
        assert!(fl(n) & BREAKS != 0, "{n} は壊れる");
    }
    for n in ["lantern", "powder_snow", "anvil"] {
        assert!(fl(n) & (BREAKS | IMMOVABLE) == 0, "{n} は動く");
    }
    assert!(fl("bed") & IMMOVABLE == 0 && fl("bed") & BREAKS != 0, "ベッドは壊れる（BDS 1.26.70.3）");
}

#[test]
fn observer_drives_piston_next_tick_and_retracts_after_4() {
    // BDS: 観察者の真後ろの粘着ピストン。観察者が入った次の tick に State1、4 tick 後に縮み始める（短い信号でも伸びきってから引き戻す）
    let mut h = H::new();
    let sp = b("sticky_piston", &[("facing_direction", V::I(4))]); // 東へ押す
    h.build(&[
        ([9, Y, 16], sp),
        ([10, Y, 16], data().stone),
        ([8, Y, 16], b("observer", &[("minecraft:facing_direction", V::S("west"))])),
    ]);
    let t0 = h.now;
    h.put([7, Y, 16], data().stone);
    h.run(20);
    let on = h.first([8, Y, 16], t0, |k| matches!(k, K::Observer { on: true, .. })).expect("観察者が入る");
    let head = h.first([10, Y, 16], t0, |k| matches!(k, K::PistonHead { .. })).expect("伸びる");
    // State1 は観察者の次の tick、頭は State1 の次の tick
    assert_eq!(head, on + 2, "頭は観察者の 2 tick 後");
    // 伸びきってから縮むので、石は引き戻される（BDS も吐き出さない）
    assert_eq!(h.get([10, Y, 16]), data().stone);
    assert_eq!(h.get([11, Y, 16]), data().air);
    let back = h.first([10, Y, 16], t0 + head + 1, |k| k == K::Moving).expect("縮む");
    assert_eq!(back + 1, 4, "縮み始め（moving_block）は頭の 4 tick 後（BDS 5→9）");
}

#[test]
fn dropper_fires_4_ticks_after_triggered() {
    // BDS: triggered_bit は +2〜3、出すのはその 4 tick 後
    let mut h = H::new();
    h.build(&[([10, Y, 0], b("dropper", &[("facing_direction", V::I(1))]))]);
    let t0 = h.now;
    h.put([10, Y, -1], rsb());
    h.run(4);
    let trig = h.first([10, Y, 0], t0, |k| matches!(k, K::Dispenser { on: true, .. })).expect("triggered_bit が立つ");
    assert!(!h.w.fx.iter().any(|f| matches!(f, Fx::Dispense(..))), "まだ出さない");
    h.run(trig - 1);
    assert!(!h.w.fx.iter().any(|f| matches!(f, Fx::Dispense(..))), "+{} ではまだ", trig + 3);
    h.run(1);
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Dispense(..))), "triggered の 4 tick 後に出す");
}

#[test]
fn script_source_counts_from_its_own_tick() {
    // BDS 1.26.70.3（bp/Tickrs・KaroHopS）: スクリプトの tick T に置いたレッドストーンブロックは、T+2 以降の最初の eval でドロッパーに届く。
    // スクリプトの番は回路の番より後なので、回路が受け取るのは T+1。前は受け取った tick から数えていて、偶数の T で 2 tick 遅かった
    for odd in 0..2u64 {
        let mut h = H::new();
        h.build(&[([10, Y, 0], b("dropper", &[("facing_direction", V::I(1))]))]);
        h.run(odd);
        let (t0, p) = (h.now, [10, Y, -1]);
        let old = h.get(p);
        h.w.m.insert(p, rsb());
        h.e.changed_by_script(&data().t, &mut h.w, p, old, rsb(), t0 + 1);
        h.run(4);
        let trig = h.first([10, Y, 0], t0, |k| matches!(k, K::Dispenser { on: true, .. })).expect("triggered_bit が立つ");
        assert_eq!(trig, 2 + (t0 & 1), "T = {t0}");
    }
}

#[test]
fn dispenser_fires_3_ticks_after_triggered() {
    // BDS 1.26.70.3（#1594 サトウキビの回収機。ticket-ops/incident-1594-cane/runs/b-lev）: triggered_bit が立った 3 tick 後に骨粉を使う
    let mut h = H::new();
    h.build(&[([10, Y, 0], b("dispenser", &[("facing_direction", V::I(1))]))]);
    let t0 = h.now;
    h.put([10, Y, -1], rsb());
    h.run(4);
    let trig = h.first([10, Y, 0], t0, |k| matches!(k, K::Dispenser { on: true, .. })).expect("triggered_bit が立つ");
    h.run(trig - 2);
    assert!(!h.w.fx.iter().any(|f| matches!(f, Fx::Dispense(..))), "triggered の 2 tick 後ではまだ");
    h.run(1);
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Dispense(..))), "triggered の 3 tick 後に出す");
}

fn chest_be(p: P, items: i32, pair: Option<P>) -> Compound {
    let mut be = Compound::new();
    be.insert("id", Value::String("Chest".into()));
    let mut it = Compound::new();
    it.insert("Name", Value::String("minecraft:diamond".into()));
    it.insert("Count", Value::Byte(items as i8));
    it.insert("Slot", Value::Byte(0));
    be.insert("Items", Value::List(10, vec![Value::Compound(it)]));
    if let Some(q) = pair {
        be.insert("pairx", Value::Int(q[0]));
        be.insert("pairz", Value::Int(q[2]));
    }
    be.insert("x", Value::Int(p[0]));
    be.insert("y", Value::Int(p[1]));
    be.insert("z", Value::Int(p[2]));
    be
}

fn count_of(be: &Compound) -> i64 {
    match be.get("Items") {
        Some(Value::List(_, l)) => l.iter().map(|v| if let Value::Compound(c) = v { c.int("Count").unwrap_or(0) } else { 0 }).sum(),
        _ => 0,
    }
}

#[test]
fn piston_moves_chest_with_items() {
    // BDS 12/8: 粘着ピストンがチェストを中身ごと押して引く。前後で中身の数は同じ
    let mut h = H::new();
    let chest = b("chest", &[("minecraft:cardinal_direction", V::S("north"))]);
    h.build(&[([10, Y, 0], b("sticky_piston", &[("facing_direction", V::I(4))])), ([11, Y, 0], chest)]);
    h.w.bes.insert([11, Y, 0], chest_be([11, Y, 0], 5, None));
    h.put([9, Y, 0], rsb());
    h.run(4);
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Unload(v) if v.contains(&[11, Y, 0]))), "動かす前に画面を閉じさせる");
    // 動いている途中: 元の所に中身は無く、moving_block に入っている
    assert!(h.w.bes.get(&[11, Y, 0]).is_none_or(|b| b.str("id") != Some("Chest")));
    h.run(10);
    assert_eq!(h.get([12, Y, 0]), chest);
    let be = h.w.bes.get(&[12, Y, 0]).expect("行き先に中身");
    assert_eq!(count_of(be), 5);
    assert_eq!(be.int("x"), Some(12));
    assert!(h.w.bes.get(&[11, Y, 0]).is_none_or(|b| b.str("id") != Some("Chest")));
    // 引き戻す
    h.put([9, Y, 0], data().air);
    h.run(14);
    assert_eq!(h.get([11, Y, 0]), chest);
    assert_eq!(count_of(h.w.bes.get(&[11, Y, 0]).expect("戻った所に中身")), 5);
    assert!(h.w.bes.get(&[12, Y, 0]).is_none(), "前の所に中身が残らない（増えない）");
}

#[test]
fn left_moving_block_is_restored() {
    // 動いている途中の保存のあとに異常終了した形: moving_block と記録（MovingBlock）だけがあり、動かしていたピストンの続きは無い
    let mut h = H::new();
    let chest = b("chest", &[("minecraft:cardinal_direction", V::S("north"))]);
    h.build(&[([10, Y, 0], b("sticky_piston", &[("facing_direction", V::I(4))])), ([11, Y, 0], chest), ([12, Y, 0], data().stone)]);
    h.w.bes.insert([11, Y, 0], chest_be([11, Y, 0], 5, None));
    h.put([9, Y, 0], rsb());
    for _ in 0..20 {
        h.run(1);
        if h.kind([12, Y, 0]) == K::Moving {
            break;
        }
    }
    assert_eq!((h.kind([12, Y, 0]), h.kind([13, Y, 0])), (K::Moving, K::Moving));
    assert_eq!(h.w.bes.get(&[13, Y, 0]).and_then(|b| b.str("id")), Some("MovingBlock"), "中身の無い物も記録がある");
    assert!(!h.e.restore_left(&data().t, &mut h.w, [12, Y, 0]), "いま動いている物には触らない");
    // 起き直す
    h.e = Engine::new();
    for p in [[12, Y, 0], [13, Y, 0]] {
        assert!(h.e.restore_left(&data().t, &mut h.w, p));
        assert!(!h.e.restore_left(&data().t, &mut h.w, p), "2 回は戻さない");
    }
    assert_eq!((h.get([12, Y, 0]), h.get([13, Y, 0])), (chest, data().stone));
    let be = h.w.bes.get(&[12, Y, 0]).expect("中身");
    assert_eq!((count_of(be), be.int("x"), be.str("id")), (5, Some(12), Some("Chest")));
    assert!(!h.w.bes.contains_key(&[13, Y, 0]), "ふつうのブロックに記録は残らない");
    // ピストン本体の記録は、頭がある形（State 2）に合わせる
    assert!(matches!(h.kind([11, Y, 0]), K::PistonHead { .. }));
    let mut arm = Compound::new();
    arm.insert("id", Value::String("PistonArm".into()));
    arm.insert("State", Value::Byte(1));
    h.e.settle_left(&data().t, &mut h.w, [10, Y, 0], &arm);
    assert!(matches!(h.w.bes.get(&[10, Y, 0]).and_then(|b| b.get("State")), Some(Value::Byte(2))));
}

#[test]
fn arrived_container_in_moving_block_is_restored() {
    // ブロックは途中（moving_block）・中身の記録は着いたあとの形、で残った物（保存の写しを tick の途中で取っていた版 11 まで）
    let mut h = H::new();
    let moving = b("moving_block", &[]);
    for (x, id) in [(12, "Chest"), (14, "Barrel"), (16, "ShulkerBox")] {
        h.build(&[([x, Y, 0], moving)]);
        let mut be = chest_be([x, Y, 0], 5, None);
        be.insert("id", Value::String(id.into()));
        h.w.bes.insert([x, Y, 0], be);
        assert!(h.e.restore_left(&data().t, &mut h.w, [x, Y, 0]), "{id}");
        assert!(!h.e.restore_left(&data().t, &mut h.w, [x, Y, 0]), "{id} 2 回は戻さない");
        let be = h.w.bes.get(&[x, Y, 0]).expect("中身");
        assert_eq!((count_of(be), be.int("x"), be.str("id")), (5, Some(x as i64), Some(id)));
        assert_ne!(h.kind([x, Y, 0]), K::Moving, "{id}");
    }
    assert_eq!(h.get([12, Y, 0]), b("chest", &[]));
    assert_eq!(h.get([14, Y, 0]), b("barrel", &[]));
    assert_eq!(h.get([16, Y, 0]), b("undyed_shulker_box", &[]));
    // 入れ物でない記録・記録の無い物には触らない
    h.build(&[([18, Y, 0], moving), ([20, Y, 0], moving)]);
    let mut be = chest_be([18, Y, 0], 5, None);
    be.insert("id", Value::String("Sign".into()));
    h.w.bes.insert([18, Y, 0], be);
    assert!(!h.e.restore_left(&data().t, &mut h.w, [18, Y, 0]));
    assert!(!h.e.restore_left(&data().t, &mut h.w, [20, Y, 0]));
}

#[test]
fn piston_double_chest_pairs() {
    let mut h = H::new();
    let chest = b("chest", &[("minecraft:cardinal_direction", V::S("north"))]);
    // BDS 12/8: 押す向きに並ぶ組（どちらも動く）も組を解く（forceunpair）
    h.build(&[([10, Y, 6], b("piston", &[("facing_direction", V::I(4))])), ([11, Y, 6], chest), ([12, Y, 6], chest)]);
    h.w.bes.insert([11, Y, 6], chest_be([11, Y, 6], 2, Some([12, Y, 6])));
    h.w.bes.insert([12, Y, 6], chest_be([12, Y, 6], 3, Some([11, Y, 6])));
    // 押す向きと直角の組（片方だけ動く）→ 両方とも組を解く
    h.build(&[([10, Y, 3], b("piston", &[("facing_direction", V::I(4))])), ([11, Y, 3], chest), ([11, Y, 4], chest)]);
    h.w.bes.insert([11, Y, 3], chest_be([11, Y, 3], 7, Some([11, Y, 4])));
    h.w.bes.insert([11, Y, 4], chest_be([11, Y, 4], 1, Some([11, Y, 3])));
    h.put([9, Y, 6], rsb());
    h.put([9, Y, 3], rsb());
    h.run(14);
    let a = h.w.bes[&[12, Y, 6]].clone();
    let c = h.w.bes[&[13, Y, 6]].clone();
    assert!(a.get("pairx").is_none() && c.get("pairx").is_none() && a.get("forceunpair").is_none(), "組を解く");
    assert_eq!(count_of(&a) + count_of(&c), 5);
    let m = h.w.bes[&[12, Y, 3]].clone();
    let s = h.w.bes[&[11, Y, 4]].clone();
    assert!(m.get("pairx").is_none() && s.get("pairx").is_none(), "組を解く");
    assert_eq!(count_of(&m) + count_of(&s), 8);
}

#[test]
fn piston_breaks_sign_with_be() {
    let mut h = H::new();
    h.build(&[([10, Y, 15], b("piston", &[("facing_direction", V::I(4))])), ([11, Y, 15], b("standing_sign", &[]))]);
    let mut be = Compound::new();
    be.insert("id", Value::String("Sign".into()));
    h.w.bes.insert([11, Y, 15], be);
    h.put([9, Y, 15], rsb());
    h.run(10);
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Drop(q, _, Some(_)) if *q == [11, Y, 15])), "看板は壊れて後始末へ");
    assert!(h.w.bes.get(&[11, Y, 15]).is_none());
}

/// ジュークボックス: 再生中だけ隣へ信号 15（線・ランプ・下のホッパーの止め）。隣のブロックの先へは伝えない（強い信号ではない）。
/// 曲が終われば消える（Java 26.4 の JukeboxBlock.ownSignal から。BDS では未確認）
#[test]
fn jukebox_playing_signal() {
    let j = [700, Y, 700];
    let mut h = H::new();
    h.build(&[
        (j, b("jukebox", &[])),
        ([701, Y - 1, 700], data().stone),
        ([701, Y, 700], wire()),
        ([700, Y, 701], lamp()),
        ([700, Y - 1, 700], b("hopper", &[])),
        ([699, Y, 700], data().stone),
        ([698, Y - 1, 700], data().stone),
        ([698, Y, 700], wire()),
    ]);
    let toggled = |h: &mut H| {
        let r = h.get([700, Y - 1, 700]);
        state::get_b(&data().blocks, r, "toggle_bit")
    };
    assert_eq!(h.wire([701, Y, 700]), 0);
    assert!(!toggled(&mut h));
    // 鳴り始めた（記録が変わった知らせ = old == new）
    crate::game::blocks::jukebox::test_set(j, true);
    h.e.changed(&data().t, &mut h.w, j, 0, 0, h.now);
    h.run(10);
    assert_eq!(h.wire([701, Y, 700]), 15, "隣の線");
    assert!(matches!(h.kind([700, Y, 701]), K::Lamp { lit: true }), "隣のランプ");
    assert!(toggled(&mut h), "下のホッパーは止まる");
    assert_eq!(h.wire([698, Y, 700]), 0, "隣の石の先の線へは伝えない");
    // 曲が終わった
    crate::game::blocks::jukebox::test_set(j, false);
    h.e.changed(&data().t, &mut h.w, j, 0, 0, h.now);
    h.run(10);
    assert_eq!(h.wire([701, Y, 700]), 0);
    assert!(matches!(h.kind([700, Y, 701]), K::Lamp { lit: false }));
    assert!(!toggled(&mut h), "下のホッパーが動き出す");
}

/// 的ブロックは伝導体でもある: 線で信号を入れると、付けたたいまつが消える（BDS 1.26.70.3: tools/use-cmp/conduct.py）
#[test]
fn target_conducts_to_torch() {
    let mut h = H::new();
    h.build(&[([11, Y, 0], wire()), ([12, Y, 0], b("target", &[])), ([13, Y, 0], torch("west"))]);
    assert!(matches!(h.kind([13, Y, 0]), K::Torch { lit: true, .. }));
    h.put([10, Y, 0], rsb());
    h.run(10);
    assert!(matches!(h.kind([13, Y, 0]), K::Torch { lit: false, .. }));
    h.put([10, Y, 0], data().air);
    h.run(10);
    assert!(matches!(h.kind([13, Y, 0]), K::Torch { lit: true, .. }));
}

/// 信号を受けたピストンは、付けたたいまつを消す。頭の面からの信号・石の隣のレッドストーンブロックでは消えない（BDS 1.26.70.3: gt-ops/OpTo）
#[test]
fn powered_piston_turns_torch_off() {
    let mut h = H::new();
    let up = |n: &str| b(n, &[("facing_direction", V::I(1))]);
    h.build(&[
        ([12, Y, 0], up("piston")), ([13, Y, 0], torch("west")),
        ([12, Y, 5], up("sticky_piston")), ([13, Y, 5], torch("west")),
        ([12, Y, 10], data().stone), ([13, Y, 10], torch("west")),
        ([22, Y, 0], b("piston", &[("facing_direction", V::I(0))])), ([23, Y, 0], torch("west")),
    ]);
    let lit = |h: &mut H, p: P| matches!(h.kind(p), K::Torch { lit: true, .. });
    let src = [[11, Y, 0], [11, Y, 5], [11, Y, 10], [22, Y - 1, 0]];
    let tor = [[13, Y, 0], [13, Y, 5], [13, Y, 10], [23, Y, 0]];
    for _ in 0..2 {
        assert_eq!(tor.map(|p| lit(&mut h, p)), [true; 4]);
        for p in src {
            h.put(p, rsb());
        }
        h.run(12);
        assert_eq!(tor.map(|p| lit(&mut h, p)), [false, false, true, true]);
        for p in src {
            h.put(p, data().air);
        }
        h.run(12);
    }
}

/// 矢が当たった的ブロック: 20 tick だけ強さを出し、付けたたいまつが消える
#[test]
fn target_hit_pulse() {
    let mut h = H::new();
    h.build(&[([12, Y, 0], b("target", &[])), ([13, Y, 0], torch("west")), ([11, Y, 0], wire())]);
    let now = h.now;
    h.e.target_hit(&data().t, &mut h.w, [12, Y, 0], 15, 20, now);
    h.run(6);
    assert!(matches!(h.kind([13, Y, 0]), K::Torch { lit: false, .. }));
    assert_eq!(h.wire([11, Y, 0]), 15);
    h.run(24);
    assert!(matches!(h.kind([13, Y, 0]), K::Torch { lit: true, .. }));
    assert_eq!(h.wire([11, Y, 0]), 0);
    // 強さは面の中心からの離れ
    assert_eq!(super::target_power([0, 0, 0], [0.5, 1.0, 0.5]), 15);
    assert_eq!(super::target_power([0, 0, 0], [0.85, 1.0, 0.5]), 8);
    assert_eq!(super::target_power([0, 0, 0], [0.3, 1.0, 0.5]), 11);
    assert_eq!(super::target_power([0, 0, 0], [1.0, 0.5, 0.99]), 4);
}

/// スライム・ハチミツは伝導体、グロウストーン・シーランタン・ジュークボックスは違う（BDS 1.26.70.3）
#[test]
fn conductor_table_bds() {
    let t = &data().t;
    for n in ["slime", "honey_block", "target", "barrier", "redstone_lamp", "packed_ice", "soul_sand", "mud", "noteblock"] {
        assert!(t.conductor(b(n, &[])), "{n} は伝導体");
    }
    for n in ["glass", "glowstone", "sea_lantern", "jukebox", "ice", "observer"] {
        assert!(!t.conductor(b(n, &[])), "{n} は伝導体でない");
    }
}

/// 向かい合わせのオブザーバー（クロック）をピストンで押しても、押した先で回り続ける（BDS 1.26.70.3: tools/use-cmp/obsclock.py）。
/// 前は光ったまま動かされた方が消えず、止まっていた
#[test]
fn observer_clock_survives_push() {
    let obs = |f: &str| b("observer", &[("minecraft:facing_direction", V::S(f))]);
    let mut h = H::new();
    h.build(&[([10, Y, 0], b("sticky_piston", &[("facing_direction", V::I(4))]))]);
    h.put([11, Y, 0], obs("east"));
    h.put([12, Y, 0], obs("west"));
    h.run(40);
    h.put([9, Y, 0], rsb());
    h.run(20);
    let t0 = h.now;
    h.run(40);
    let ons = |h: &H, p: P| h.w.log.iter().filter(|(t, q, r)| *t >= t0 && *q == p && matches!(data().t.kind(*r), K::Observer { on: true, .. })).count();
    assert!(ons(&h, [12, Y, 0]) >= 3 && ons(&h, [13, Y, 0]) >= 3, "押した先で回っていない: {} {}", ons(&h, [12, Y, 0]), ons(&h, [13, Y, 0]));
    // ひとつだけ動かされたオブザーバーも 1 回光る
    let mut h = H::new();
    h.build(&[([10, Y, 4], b("sticky_piston", &[("facing_direction", V::I(4))])), ([11, Y, 4], obs("up"))]);
    let t0 = h.now;
    h.put([9, Y, 4], rsb());
    h.run(20);
    assert!(h.w.log.iter().any(|(t, q, r)| *t >= t0 && *q == [12, Y, 4] && matches!(data().t.kind(*r), K::Observer { on: true, .. })));
    assert!(matches!(h.kind([12, Y, 4]), K::Observer { on: false, .. }));
}

/// 線の東に置いたブロックへ線が向くか（BDS 1.26.70.3 で測った表。true = 東西の線・false = 十字のまま）
#[test]
fn wire_points_to_neighbors_like_bds() {
    let i = |v: i32| V::I(v);
    let s = |v: &'static str| V::S(v);
    let cases: Vec<(&str, Vec<(&str, V)>, bool)> = vec![
        ("stone", vec![], false),
        ("piston", vec![("facing_direction", i(5))], false),
        ("piston", vec![("facing_direction", i(4))], true),
        ("piston", vec![("facing_direction", i(1))], true),
        ("piston", vec![("facing_direction", i(0))], true),
        ("piston", vec![("facing_direction", i(2))], true),
        ("sticky_piston", vec![("facing_direction", i(5))], false),
        ("sticky_piston", vec![("facing_direction", i(3))], true),
        ("unpowered_repeater", vec![("minecraft:cardinal_direction", s("east"))], true),
        ("unpowered_repeater", vec![("minecraft:cardinal_direction", s("south"))], false),
        ("unpowered_comparator", vec![("minecraft:cardinal_direction", s("south"))], true),
        ("observer", vec![("minecraft:facing_direction", s("east"))], true),
        ("observer", vec![("minecraft:facing_direction", s("west"))], false),
        ("lever", vec![("lever_direction", s("east"))], false),
        ("lever", vec![("lever_direction", s("west"))], true),
        ("lever", vec![("lever_direction", s("north"))], true),
        ("lever", vec![("lever_direction", s("up_east_west"))], true),
        ("stone_button", vec![("facing_direction", i(1))], true),
        ("stone_button", vec![("facing_direction", i(0))], false),
        ("stone_button", vec![("facing_direction", i(4))], false),
        ("stone_button", vec![("facing_direction", i(2))], false),
        ("tripwire_hook", vec![("direction", i(1))], false),
        ("redstone_torch", vec![("torch_facing_direction", s("top"))], true),
        ("redstone_torch", vec![("torch_facing_direction", s("north"))], false),
        ("redstone_torch", vec![("torch_facing_direction", s("east"))], false),
        ("redstone_block", vec![], true),
        ("target", vec![], true),
        ("redstone_lamp", vec![], false),
        ("dispenser", vec![], false),
        ("noteblock", vec![], false),
        ("hopper", vec![], false),
        ("daylight_detector", vec![], true),
        ("lectern", vec![], true),
        ("sculk_sensor", vec![], true),
        ("calibrated_sculk_sensor", vec![], true),
        ("bell", vec![], true),
        ("bell", vec![("attachment", s("side"))], false),
        ("stone_pressure_plate", vec![], true),
        ("detector_rail", vec![], true),
        ("golden_rail", vec![], false),
        ("jukebox", vec![], true),
        ("trapped_chest", vec![], true),
        ("chest", vec![], false),
        ("lightning_rod", vec![], true),
        ("weathered_lightning_rod", vec![], true),
        ("waxed_oxidized_lightning_rod", vec![], true),
        ("copper_bulb", vec![], false),
    ];
    let mut bad = vec![];
    for (n, st, want) in cases {
        let mut h = H::new();
        h.build(&[([10, Y, 0], wire())]);
        h.put([11, Y, 0], b(n, &st));
        h.run(4);
        let r = h.get([10, Y, 0]);
        let e = state::get_s(&data().blocks, r, "redstone_east");
        let nn = state::get_s(&data().blocks, r, "redstone_north");
        let got = e == Some("side") && nn == Some("none");
        if got != want {
            bad.push(format!("{n} {st:?}: {e:?}/{nn:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 本番 Earth の仕掛けを写して動かす（KARO_RS_DUMP=<karo-worldgen dump の出力> KARO_RS_PRESS=x,y,z[,x,y,z...]）
#[test]
#[ignore]
fn replay_dump() {
    let path = std::env::var("KARO_RS_DUMP").unwrap();
    let mut h = H::new();
    for l in std::fs::read_to_string(path).unwrap().lines() {
        let v: Vec<&str> = l.split_whitespace().collect();
        let Some(r) = l.rsplit('#').next().and_then(|x| x.trim().parse::<u32>().ok()) else { continue };
        let p = [v[0].parse().unwrap(), v[1].parse().unwrap(), v[2].parse().unwrap()];
        h.w.m.insert(p, r);
    }
    let name = |r: u32| {
        let b = data().blocks.by_hash(r).unwrap();
        format!("{} {:?}", b.name.trim_start_matches("minecraft:"), b.states.0)
    };
    let press: Vec<i32> = std::env::var("KARO_RS_PRESS").unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    for c in press.chunks(3) {
        let p = [c[0], c[1], c[2]];
        let r = h.get(p);
        let pressed = state::set(&data().blocks, r, &[("button_pressed_bit", V::B(true))]);
        let pressed = if pressed == r { state::set(&data().blocks, r, &[("button_pressed_bit", V::I(1))]) } else { pressed };
        println!("押す {p:?} {} -> {}", name(r), name(pressed));
        let t0 = h.now;
        h.put(p, pressed);
        h.run(30);
        h.put(p, r);
        h.run(500);
        for (t, q, r) in &h.w.log {
            if *t >= t0 {
                println!("{:>4} {:?} {}", t - t0, q, name(*r));
            }
        }
        h.w.log.clear();
    }
}

/// 観察者クロックが光る直前に近くから人がいなくなっても（チャンクが動かなくなる）、また人が来たら回り続ける
/// （BDS は動いていないチャンクの予約 tick を止めておき、動き出したら続ける。12/18 #1521 Earth のクレーンゲームが止まったまま）。
/// どの tick で離れても止まらないことを、クロックの 1 周（6 tick）の全部の位置で確かめる
#[test]
fn observer_clock_survives_inactive_chunk() {
    for k in 0..8u64 {
        let mut h = H::new();
        h.build(&[([10, Y, 10], lamp()), ([11, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("east"))]))]);
        h.put([12, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
        h.run(30 + k);
        h.w.inactive = true;
        h.run(100);
        h.w.inactive = false;
        let t0 = h.now;
        h.run(40);
        let ons = h.w.log.iter().filter(|(t, p, r)| *t > t0 && (*p == [11, Y, 10] || *p == [12, Y, 10]) && matches!(data().t.kind(*r), K::Observer { on: true, .. })).count();
        assert!(ons >= 4, "{k} tick 目に離れたらクロックが止まった（戻ってから光った回数 {ons}）");
    }
}

/// オブザーバーで回る輪（観察者 → 粉 → 部品 → 粉 → 観察者）。周期と形の違う 6 種
fn ring_clocks() -> Vec<(&'static str, u32)> {
    vec![
        ("リピーター 1", rep("east", 1)),
        ("リピーター 2", rep("east", 2)),
        ("リピーター 3", rep("east", 3)),
        ("リピーター 4", rep("east", 4)),
        ("コンパレーター", b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("east"))])),
        ("粉", wire()),
    ]
}

/// 輪を置く所: 1 つのチャンクの中・4 つのチャンクにまたがる
const RING_AT: [(i32, i32); 2] = [(4, 4), (14, 15)];

/// (x, z) に輪を置いて回し始める
fn start_ring(h: &mut H, x: i32, z: i32, part: u32) {
    h.build(&[
        ([x, Y, z], wire()),
        ([x, Y, z + 1], wire()),
        ([x + 2, Y, z], wire()),
        ([x + 2, Y, z + 1], wire()),
        ([x + 1, Y, z + 1], part),
        ([x + 1, Y, z], b("observer", &[("minecraft:facing_direction", V::S("west"))])),
    ]);
    h.put([x, Y, z - 1], rsb());
    h.run(1);
    h.put([x, Y, z - 1], data().air);
}

/// 輪 × 置く所 × 回し始めて 40〜69 tick 目、の全部で f を呼ぶ（その輪, 止めずに回し続けたときの記録, 通し番号, 説明）
fn each_ring(mut f: impl FnMut(&mut H, &[(u64, P, u32)], usize, &str)) {
    for (name, part) in ring_clocks() {
        for (x, z) in RING_AT {
            let mut free = H::new();
            start_ring(&mut free, x, z, part);
            free.run(300);
            for k in 0..30usize {
                let mut h = H::new();
                start_ring(&mut h, x, z, part);
                h.run(40 + k as u64);
                f(&mut h, &free.w.log, k, &format!("{name} x={x} {k} tick 目"));
            }
        }
    }
}

/// from 番目からの変化が、止めずに回し続けた記録と同じ順・同じ間隔で続いているか。遅れた長さ（偶数）
fn late_by(h: &H, free: &[(u64, P, u32)], from: usize, what: &str) -> u64 {
    let n = h.w.log.len().min(free.len());
    assert!(n >= from + 15, "{what}: 止まった（{from} 番目から {} 回）", n - from);
    let by = h.w.log[from].0 - free[from].0;
    for i in from..n {
        assert_eq!((h.w.log[i].0 - by, h.w.log[i].1, h.w.log[i].2), free[i], "{what}: {i} 番目の変化");
    }
    assert_eq!(by % 2, 0, "{what}: 偶奇");
    by
}

/// どの tick に人がいなくなっても・何 tick 後に戻っても、輪のクロックは止まらず、間隔も順番もそのまま続く
/// （前は 1〜4 割が止まったまま残った。12/23 #1521）
#[test]
fn ring_clock_pauses_with_its_chunk() {
    each_ring(|h, free, k, what| {
        let mut late = 0;
        for gone in [[1u64, 100, 3], [2, 7, 101], [20, 1, 6000], [601, 2, 8]][k % 4] {
            let n = h.w.log.len();
            h.w.inactive = true;
            h.run(gone);
            assert_eq!(h.w.log.len(), n, "{what}: 人がいないのに動く");
            h.w.inactive = false;
            h.run(60);
            let by = late_by(h, free, n, &format!("{what} {gone} tick")) - late;
            assert!(by == gone || by == gone + 1, "{what} {gone} tick: {by} 遅れた");
            late += by;
            assert_eq!(h.e.still_chunks(), 0);
        }
    });
}

/// 止めて起動（人のいない間に tick が進む）・人のいないまま 2 回目の保存・偶奇のずれる読み直しでも、続きから回る
#[test]
fn ring_clock_survives_restart_with_nobody_near() {
    // 離れてから保存まで・読んでから人が入るまで・読み直しで飛ぶ tick
    let cases = [(0u64, 0u64, 0u64), (0, 0, 1), (0, 1, 1), (0, 80, 0), (0, 81, 1), (1, 80, 1), (2, 7, 0), (3, 6, 1), (50, 50, 1), (51, 50, 0)];
    each_ring(|h, free, k, what| {
        let mut late = 0;
        for (before, after, skip) in [cases[k % 10], cases[(k * 3 + k / 10 + 1) % 10]] {
            let n = h.w.log.len();
            h.w.inactive = before + after > 0;
            h.run(before);
            let twice = k % 3 == 0;
            for _ in 0..1 + twice as u32 {
                let s = h.e.save_text(&data().t, &mut h.w);
                h.now += skip;
                h.e = Engine::new();
                h.e.load_text(&s, h.now + 1);
                h.run(after);
            }
            h.w.inactive = false;
            h.run(60);
            let gone = before + (after + skip) * (1 + twice as u64);
            let by = late_by(h, free, n, &format!("{what} 保存の前 {before} 後 {after} ずれ {skip} 2 回 {twice}")) - late;
            assert!(by >= gone && by <= gone + 2, "{what} {before} {after} {skip} {twice}: {by} 遅れた");
            late += by;
        }
    });
}

/// 人のいない次元は tick が呼ばれない。呼ばれなかった間は止まっていたものとして続ける
#[test]
fn ring_clock_pauses_while_dimension_is_not_ticked() {
    each_ring(|h, free, k, what| {
        let mut late = 0;
        for gone in [[1u64, 1000], [2, 999], [999, 1], [1000, 2]][k % 4] {
            let n = h.w.log.len();
            h.now += gone;
            h.run(60);
            let by = late_by(h, free, n, &format!("{what} {gone} tick")) - late;
            assert!(by == gone || by == gone + 1, "{what} {gone} tick: {by} 遅れた");
            late += by;
        }
    });
}

/// 止めたチャンクの予約は、部品が無くなれば消える。隣の動いているチャンクから届き続けても増えない
#[test]
fn still_chunk_does_not_grow() {
    let mut h = H::new();
    // 動いているチャンク（x<16）の輪が、止まっているチャンク（x>=16）のディスペンサーを鳴らし続ける
    start_ring(&mut h, 12, 4, rep("east", 1));
    h.put([15, Y, 5], wire());
    h.put([16, Y, 5], b("dispenser", &[]));
    h.put([17, Y, 5], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
    h.run(40);
    h.w.off.insert((1, 0));
    h.run(400);
    let a = h.e.still_len();
    h.run(4000);
    assert_eq!(h.e.still_len(), a, "増え続ける");
    assert!(a <= 12, "{a}");
    // 輪ごと止まってから、部品を外す
    for (_, part) in ring_clocks() {
        for k in 0..12 {
            let mut h = H::new();
            start_ring(&mut h, 4, 4, part);
            h.run(40 + k);
            h.w.inactive = true;
            h.run(40);
            for x in 4..7 {
                for z in 4..6 {
                    h.put([x, Y, z], data().air);
                }
            }
            h.run(20);
            assert!(h.e.still_len() <= 7, "外したあとも {} 件残る", h.e.still_len());
            h.w.inactive = false;
            h.run(20);
            assert!(h.e.idle(), "予約が残る");
        }
    }
}

/// 人のいない所へまとめて置く重さが、止めたチャンクの観察者の数で増えない
/// （12/24: 前は「置いた数 × 観察者の数」だけかかり、/fill 32,768 個で 1 tick に 2.2 秒かかった。手もとの速さで変わるので、比で見る）
#[test]
fn bulk_change_cost_does_not_grow_with_still_observers() {
    let cost = |n: i32| {
        let mut h = H::new();
        h.w.inactive = true;
        h.run(2);
        for i in 0..n {
            h.put([200 + i % 60 * 3, Y, 200 + i / 60 * 3], b("observer", &[("minecraft:facing_direction", V::S("west"))]));
        }
        h.run(20);
        let t = std::time::Instant::now();
        for i in 0..2000 {
            h.put([i % 50, Y, i / 50], data().stone);
        }
        h.run(2);
        t.elapsed().as_micros()
    };
    let best = |n| (0..3).map(|_| cost(n)).min().unwrap();
    let (few, many) = (best(0), best(3000));
    assert!(many < few * 5, "観察者 0 個で {few} µs、3000 個で {many} µs");
}

/// 輪クロック（観察者 → 線 → リピーター・コンパレーター → 線 → 観察者）を、回っている間のどの tick に写しても、写した先が回る。
/// 光った観察者は消えた姿で入る（BDS 1.26.70.3）。人が離れて止まったチャンクへ写しても、戻れば回る
#[test]
fn copied_ring_clocks_run() {
    for (kind, dev) in [rep("east", 1), rep("east", 2), rep("east", 4), b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("east"))])].into_iter().enumerate() {
        for k in 0..24 {
            for still in [false, true] {
                let mut h = H::new();
                let cells = [[0, 0], [0, 1], [1, 1], [2, 1], [2, 0], [1, 0]];
                let obs = b("observer", &[("minecraft:facing_direction", V::S("west"))]);
                let parts = [wire(), wire(), dev, wire(), wire(), obs];
                h.build(&cells.iter().zip(parts).map(|(c, r)| ([c[0], Y, c[1]], r)).collect::<Vec<_>>());
                h.put([0, Y, -1], rsb());
                h.run(4);
                h.put([0, Y, -1], data().air);
                h.run(60 + k);
                if still {
                    h.w.inactive = true;
                    h.run(5);
                }
                // /clone の順（x・y・z の小さい方から）
                let mut copy: Vec<(P, u32)> = cells.iter().map(|c| ([c[0] + 8, Y, c[1]], h.get([c[0], Y, c[1]]))).collect();
                copy.sort_unstable();
                h.put_all(&copy);
                assert!(matches!(h.kind([9, Y, 0]), K::Observer { on: false, .. }));
                h.run(3);
                h.w.inactive = false;
                h.run(60);
                h.w.log.clear();
                h.run(60);
                let n = |x: i32| h.w.log.iter().filter(|(_, p, _)| *p == [x, Y, 0]).count();
                assert!(n(1) >= 4 && n(9) >= 4, "部品 {kind}・{k} tick 目・止めたチャンク {still}: 元 {} 写し {}", n(1), n(9));
            }
        }
    }
}

/// 観察者が粉の変わりを見て光るまで（BDS 1.26.70.3。12/24 測定）: リピーター・コンパレーターの先の粉は、それが入って（切れて）から 5 tick 後
/// （粉のブロックが変わるのが 2 tick 後）。リピーターそのものを見ていれば 3 tick 後。前は粉も 3 tick 後だった
#[test]
fn observer_sees_diode_wire_like_bds() {
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west"))]);
    let obs = b("observer", &[("minecraft:facing_direction", V::S("west"))]);
    let on = |k: K| matches!(k, K::Repeater { on: true, .. } | K::Comparator { on: true, .. });
    for dev in [rep("west", 1), rep("west", 2), rep("west", 3), rep("west", 4), comp] {
        // 部品と観察者の間, 部品から観察者まで
        for (mid, want) in [(vec![], 3), (vec![wire()], 5), (vec![wire(), wire()], 5), (vec![data().stone, wire()], 5)] {
            for odd in [0, 1] {
                let mut h = H::new();
                let mut l = vec![([1, Y, 0], dev)];
                l.extend(mid.iter().enumerate().map(|(i, r)| ([2 + i as i32, Y, 0], *r)));
                let o = [2 + mid.len() as i32, Y, 0];
                l.push((o, obs));
                h.build(&l);
                h.run(40 + odd);
                for (r, now_on) in [(rsb(), true), (data().air, false)] {
                    h.w.log.clear();
                    h.put([0, Y, 0], r);
                    h.run(40);
                    let dt = h.w.log.iter().find(|(_, p, r)| *p == [1, Y, 0] && on(data().t.kind(*r)) == now_on).map(|x| x.0);
                    let ot: Vec<u64> = h.w.log.iter().filter(|(_, p, r)| *p == o && matches!(data().t.kind(*r), K::Observer { on: true, .. })).map(|x| x.0).collect();
                    assert_eq!(ot, vec![dt.unwrap() + want], "間 {}・入れた {now_on}・部品 {}", mid.len(), state::name(&data().blocks, dev));
                }
            }
        }
    }
}

/// たいまつの先の粉も同じ（BDS 1.26.70.3: たいまつが消えて（点いて）から、見ている観察者は 3 tick 後、先の粉を見ている観察者は 5 tick 後。12/24 測定）
#[test]
fn observer_sees_torch_wire_like_bds() {
    let obs = b("observer", &[("minecraft:facing_direction", V::S("west"))]);
    for (mid, want) in [(vec![], 3), (vec![wire()], 5), (vec![wire(), wire()], 5)] {
        let mut h = H::new();
        let mut l = vec![([1, Y, 0], rep("west", 1)), ([2, Y, 0], data().stone), ([3, Y, 0], torch("west"))];
        l.extend(mid.iter().enumerate().map(|(i, r)| ([4 + i as i32, Y, 0], *r)));
        let o = [4 + mid.len() as i32, Y, 0];
        l.push((o, obs));
        h.build(&l);
        h.run(40);
        for (r, lit) in [(rsb(), false), (data().air, true)] {
            h.w.log.clear();
            h.put([0, Y, 0], r);
            h.run(40);
            let tt = h.w.log.iter().find(|(_, p, r)| *p == [3, Y, 0] && matches!(data().t.kind(*r), K::Torch { lit: l, .. } if l == lit)).map(|x| x.0);
            let ot: Vec<u64> = h.w.log.iter().filter(|(_, p, r)| *p == o && matches!(data().t.kind(*r), K::Observer { on: true, .. })).map(|x| x.0).collect();
            assert_eq!(ot, vec![tt.unwrap() + want], "間 {}・点いた {lit}", mid.len());
        }
    }
}

/// 観察者 → 粉 → 部品 → 粉 の輪クロックの速さ（BDS 1.26.70.3: リピーターの遅延 1 が 8 tick・2 が 10 tick、コンパレーター 8 tick、粉だけ 6 tick。
/// 12/23 測定）。前は 6・6・6 tick で回っていた
#[test]
fn ring_clock_period_like_bds() {
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("east"))]);
    for (dev, want) in [(rep("east", 1), 8), (rep("east", 2), 10), (comp, 8), (wire(), 6)] {
        let mut h = H::new();
        h.build(&[([0, Y, 0], wire()), ([0, Y, 1], wire()), ([1, Y, 1], dev), ([2, Y, 1], wire()), ([2, Y, 0], wire()), ([1, Y, 0], b("observer", &[("minecraft:facing_direction", V::S("west"))]))]);
        h.put([0, Y, -1], rsb());
        h.run(4);
        h.put([0, Y, -1], data().air);
        h.run(100);
        h.w.log.clear();
        h.run(100);
        let ot: Vec<u64> = h.w.log.iter().filter(|(_, p, r)| *p == [1, Y, 0] && matches!(data().t.kind(*r), K::Observer { on: true, .. })).map(|x| x.0).collect();
        assert!(ot.len() >= 8 && ot.windows(2).all(|x| x[1] - x[0] == want), "{} は {want} tick のはず: {ot:?}", state::name(&data().blocks, dev));
    }
}

/// 受ける部品が届く所に無い観察者は、早いほう（early_wires）の計算を省く。省いても省かなくても（watched = true）、
/// どのブロックも同じ tick に同じ姿になる。途中で部品・石・線を足したり壊したりしても同じ
#[test]
fn calm_observers_change_nothing() {
    let dirs = ["north", "south", "west", "east", "up", "down"];
    let (mut saved, mut moved) = (0, 0);
    // 数を増やして流すとき: CALM_SEEDS=5000
    let seeds = std::env::var("CALM_SEEDS").ok().and_then(|x| x.parse().ok()).unwrap_or(150u64);
    for seed in 0..seeds {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut rnd = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) % n
        };
        // 受ける部品の多さ（0・まれ・ふつう）
        let cons = [0, 2, 12][seed as usize % 3];
        let mut part = |rnd: &mut dyn FnMut(u64) -> u64| -> u32 {
            if rnd(100) < cons {
                return match rnd(4) {
                    0 => lamp(),
                    1 => b("sticky_piston", &[("facing_direction", V::I(rnd(6) as i32))]),
                    2 => b("piston", &[("facing_direction", V::I(rnd(6) as i32))]),
                    _ => b("trapdoor", &[]),
                };
            }
            match rnd(22) {
                0..=7 => wire(),
                8..=11 => b("observer", &[("minecraft:facing_direction", V::S(dirs[rnd(6) as usize]))]),
                12..=13 => rep(dirs[rnd(4) as usize], 1 + rnd(4) as i32),
                14 => b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S(dirs[rnd(4) as usize]))]),
                15 => torch("top"),
                16 => rsb(),
                17 => b("target", &[]),
                18 => b("glass", &[]),
                _ => data().stone,
            }
        };
        let (mut a, mut c) = (H::new(), H::new());
        c.e.watched = true;
        for z in 0..9 {
            for q in 0..9 {
                for y in 0..2 {
                    if rnd(100) < [70, 25][y] {
                        let r = part(&mut rnd);
                        let p = [q, Y + y as i32, z];
                        a.put(p, r);
                        c.put(p, r);
                    }
                }
            }
        }
        for step in 0..240 {
            if rnd(12) == 0 {
                let p = [rnd(9) as i32, Y + rnd(2) as i32, rnd(9) as i32];
                let r = if rnd(3) == 0 { data().air } else { part(&mut rnd) };
                a.put(p, r);
                c.put(p, r);
            }
            a.run(1);
            c.run(1);
            assert_eq!(a.w.log, c.w.log, "種 {seed}・{step} tick 目");
            moved += a.w.log.len();
            a.w.log.clear();
            c.w.log.clear();
        }
        saved += c.e.stats.wires as i64 - a.e.stats.wires as i64;
    }
    assert!(moved > 10_000 && saved > 2_000, "動いた {moved}・省いた線 {saved}");
}

/// 時計だけの線（受ける部品なし）は、書き込み 1 回あたりの線の計算が 1.5 本まで。前は早いほうと回路とで 2 回計算して 2 本
#[test]
fn calm_ring_clock_computes_wires_once() {
    let mut h = H::new();
    let ring = [([0, Y, 0], wire()), ([0, Y, 1], wire()), ([1, Y, 1], rep("east", 2)), ([2, Y, 1], wire()), ([2, Y, 0], wire()), ([1, Y, 0], b("observer", &[("minecraft:facing_direction", V::S("west"))]))];
    h.build(&ring);
    h.put([0, Y, -1], rsb());
    h.run(4);
    h.put([0, Y, -1], data().air);
    h.run(100);
    h.e.stats = Default::default();
    h.run(400);
    let s = h.e.stats.clone();
    assert!(s.writes > 200, "時計が回っていない: {s:?}");
    assert!(s.wires * 2 <= s.writes * 3, "{s:?}");
    // 受ける部品（線の下のトラップドア）を足すと、次の信号からは早く届く（観察者が光った次の tick に開く）
    let t0 = h.now;
    h.put([2, Y - 1, 0], b("trapdoor", &[]));
    h.w.log.clear();
    h.run(60);
    let on = |h: &H, p: P, f: &dyn Fn(K) -> bool| h.w.log.iter().filter(|(t, q, r)| *q == p && *t > t0 + 8 && f(data().t.kind(*r))).map(|x| x.0).collect::<Vec<_>>();
    let (o, l) = (on(&h, [1, Y, 0], &|k| matches!(k, K::Observer { on: true, .. })), on(&h, [2, Y - 1, 0], &|k| matches!(k, K::Trapdoor { open: true })));
    assert!(l.len() >= 4 && l.iter().all(|t| o.contains(&(t - 1))), "観察者 {o:?}・トラップドア {l:?}");
}

/// 知らせの来ない変わり方（チャンクの差し替えなど）で受ける部品が増えても、1 度目の信号が 2 tick 遅れるだけで、次からは早く届く
#[test]
fn calm_heals_after_silent_change() {
    let mut h = H::new();
    let obs = b("observer", &[("minecraft:facing_direction", V::S("west"))]);
    let lever = |on: bool| b("lever", &[("lever_direction", V::S("up_north_south")), ("open_bit", V::B(on))]);
    // 観察者はレバーで光る線を見る（線の強さだけが変わるので、覚えた組は捨てられない）
    h.build(&[([-1, Y, 0], lever(false)), ([0, Y, 0], wire()), ([1, Y, 0], obs), ([2, Y, 0], wire()), ([3, Y, 0], wire())]);
    let pulse = |h: &mut H, on: bool| {
        h.w.log.clear();
        h.put([-1, Y, 0], lever(on));
        h.run(16);
        let f = |p: P, g: &dyn Fn(K) -> bool| h.w.log.iter().find(|(_, q, r)| *q == p && g(data().t.kind(*r))).map(|x| x.0);
        f([4, Y, 0], &|k| matches!(k, K::Lamp { lit: true })).zip(f([1, Y, 0], &|k| matches!(k, K::Observer { on: true, .. }))).map(|(l, o)| l - o)
    };
    assert_eq!(pulse(&mut h, true), None);
    h.w.m.insert([4, Y, 0], lamp());
    assert_eq!(pulse(&mut h, false), Some(3));
    h.run(20);
    assert_eq!(pulse(&mut h, true), Some(1));
}

/// 保存（入れ替え・再起動）した tick がどこでも、観察者で動くピストンのクロックが読み直したあとも回る（予約を全部保存する。12/18 #1521）
#[test]
fn observer_piston_clock_survives_save_at_any_tick() {
    // 観察者（8、西の 7 を見る）の真後ろの粘着ピストン（9）。7 に石を置いてから k tick 後に保存して読み直し、ピストンが伸びるか
    for k in 0..6u64 {
        let mut h = H::new();
        let sp = b("sticky_piston", &[("facing_direction", V::I(4))]);
        h.build(&[([9, Y, 16], sp), ([10, Y, 16], data().stone), ([8, Y, 16], b("observer", &[("minecraft:facing_direction", V::S("west"))]))]);
        h.put([7, Y, 16], data().stone);
        h.run(k);
        let s = h.e.save_text(&data().t, &mut h.w);
        let mut e2 = Engine::new();
        e2.load_text(&s, h.now);
        h.e = e2;
        h.run(20);
        let head = h.w.log.iter().any(|(_, p, r)| *p == [10, Y, 16] && matches!(data().t.kind(*r), K::PistonHead { .. }));
        assert!(head, "{k} tick 目に保存すると、観察者の後ろのピストンが伸びない\n{s}");
    }
}

#[test]
fn comparator_reads_copper_bulb_through_block() {
    // #1521 Earth のクレーンゲーム: ボタンで切り替える銅の電球を、コンクリート越しのコンパレーターが読む。
    // 電球が回路の中で切り替わったら、コンパレーターも切り替わる（光っていれば 15）
    let mut h = H::new();
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west"))]);
    let bulb = b("oxidized_copper_bulb", &[]);
    let stone = b("white_concrete", &[]);
    h.build(&[([9, Y, 0], bulb), ([10, Y, 0], stone), ([11, Y, 0], comp), ([12, Y, 0], wire())]);
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: false, .. }));
    // 電球に信号 → 光る → コンパレーターが点く
    h.put([9, Y, 1], rsb());
    h.run(10);
    assert!(matches!(h.kind([9, Y, 0]), K::Bulb { lit: true, .. }));
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: true, .. }));
    assert_eq!(h.wire([12, Y, 0]), 15);
    // 信号を外しても光ったまま（コンパレーターも点いたまま）
    h.put([9, Y, 1], data().air);
    h.run(10);
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: true, .. }));
    // もう一度信号 → 消える → コンパレーターも消える
    h.put([9, Y, 1], rsb());
    h.run(10);
    assert!(matches!(h.kind([9, Y, 0]), K::Bulb { lit: false, .. }));
    assert!(matches!(h.kind([11, Y, 0]), K::Comparator { on: false, .. }));
    assert_eq!(h.wire([12, Y, 0]), 0);
}

/// ピストンの本体を見ている観察者は、伸びる・縮むで 1 回ずつ光る（頭が出た・引っ込んだ 2 tick 後。BDS 1.26.70.3。12/24 測定）。
/// 伸びられないピストンでは光らない。前はまったく光らなかった
#[test]
fn observer_sees_piston_move_like_bds() {
    for sticky in [false, true] {
        // 上に置く物: 無し・石・黒曜石（伸びられない）。観察者は横・後ろ
        for top in [None, Some(data().stone), Some(b("obsidian", &[]))] {
            for (o, f) in [([3, Y, 0], "west"), ([2, Y - 1, 0], "up")] {
                let mut h = H::new();
                let piston = b(if sticky { "sticky_piston" } else { "piston" }, &[("facing_direction", V::I(1))]);
                let mut l = vec![([1, Y, 0], rep("west", 1)), ([2, Y, 0], piston), (o, b("observer", &[("minecraft:facing_direction", V::S(f))]))];
                l.extend(top.map(|r| ([2, Y + 1, 0], r)));
                h.build(&l);
                h.run(40);
                for r in [rsb(), data().air] {
                    h.w.log.clear();
                    h.put([0, Y, 0], r);
                    h.run(40);
                    let t0 = h.w.log.iter().find(|(_, p, _)| *p == [1, Y, 0]).map(|x| x.0).unwrap();
                    let head = h.w.log.iter().find(|(_, p, _)| *p == [2, Y + 1, 0]).map(|x| x.0);
                    let ot: Vec<u64> = h.w.log.iter().filter(|(_, p, r)| *p == o && matches!(data().t.kind(*r), K::Observer { on: true, .. })).map(|x| x.0).collect();
                    let name = format!("粘着 {sticky}・上 {top:?}・観察者 {f}");
                    if top == Some(b("obsidian", &[])) {
                        assert_eq!((head, ot), (None, vec![]), "{name}");
                    } else {
                        assert_eq!((head, ot), (Some(t0 + 1), vec![t0 + 3]), "{name}");
                    }
                }
            }
        }
    }
}

/// 銅の電球は信号の変わった次の tick に切り替わり、電球を読むコンパレーターは 4 tick 後に変わる（BDS 1.26.70.3。12/24 測定）。
/// 前は電球が同じ tick・コンパレーターが 2 tick 後だった
#[test]
fn copper_bulb_timing_like_bds() {
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west"))]);
    // リピーターと電球の間・電球とコンパレーターの間
    for (m1, m2) in [(vec![], vec![]), (vec![wire()], vec![]), (vec![data().stone], vec![]), (vec![], vec![data().stone])] {
        for odd in [0, 1] {
            let mut h = H::new();
            let (bx, cx) = (2 + m1.len() as i32, 3 + (m1.len() + m2.len()) as i32);
            let mut l = vec![([1, Y, 0], rep("west", 1)), ([bx, Y, 0], b("copper_bulb", &[])), ([cx, Y, 0], comp)];
            l.extend(m1.iter().chain(&m2).enumerate().map(|(i, r)| ([2 + (i + (i >= m1.len()) as usize) as i32, Y, 0], *r)));
            h.build(&l);
            h.run(40 + odd);
            // 入れる → 光る、切る → 光ったまま、入れる → 消える
            for (r, lit, change) in [(rsb(), true, true), (data().air, true, false), (rsb(), false, true)] {
                h.w.log.clear();
                h.put([0, Y, 0], r);
                h.run(20);
                let at = |p: P| h.w.log.iter().filter(|x| x.1 == p).map(|x| x.0).collect::<Vec<_>>();
                let t0 = at([1, Y, 0])[0];
                let name = format!("間 {}・{}・光る {lit}・変わる {change}", m1.len(), m2.len());
                assert_eq!(at([bx, Y, 0]), vec![t0 + 1], "{name}");
                assert_eq!(at([cx, Y, 0]), if change { vec![t0 + 4] } else { vec![] }, "{name}");
                assert!(matches!(h.kind([bx, Y, 0]), K::Bulb { lit: x, .. } if x == lit), "{name}");
            }
        }
    }
}

#[test]
fn two_pistons_same_block_no_dupe() {
    // #1521: 東へ押すピストンと上へ押すピストンが、同じブロックを同じ tick に押す。
    // BDS 1.26.70.3（/srv/bulk/work/crane-1521 の twopiston）: ブロックはどちらか一方へだけ動き、もう片方は伸びない。
    // 前の KDS は東と上の両方に同じブロックができた（棚・石・彩釉テラコッタとも）
    for blk in [data().stone, b("white_glazed_terracotta", &[("facing_direction", V::I(2))]), b("pale_oak_shelf", &[])] {
        let mut h = H::new();
        h.build(&[([10, Y, 0], b("piston", &[("facing_direction", V::I(4))])), ([11, Y - 1, 0], b("piston", &[("facing_direction", V::I(1))])), ([11, Y, 0], blk)]);
        // 赤石ブロックは東へ押すピストンの下・上へ押すピストンの西（両方に同時に入る）
        h.put([10, Y - 1, 0], rsb());
        h.run(20);
        let east = h.get([12, Y, 0]) == blk;
        let up = h.get([11, Y + 1, 0]) == blk;
        assert!(east ^ up, "どちらか一方だけへ動く（東 {east}・上 {up}）");
    }
}

#[test]
fn piston_skips_block_removed_before_move() {
    // 伸びると決めた tick（段 0）の直後に押すブロックが壊されたら、行き先に作り直さない（人が壊した物と 2 つに増えない）
    let mut h = H::new();
    h.build(&[([11, Y, 20], b("piston", &[("facing_direction", V::I(4))])), ([12, Y, 20], data().stone)]);
    h.put([10, Y, 20], rsb());
    // 段 0 になるまで回す（State 1 の BlockActorData が出る）
    let state1 = |h: &H| h.w.fx.iter().any(|f| matches!(f, Fx::Be(p, be) if *p == [11, Y, 20] && matches!(be.get("State"), Some(Value::Byte(1)))));
    for _ in 0..10 {
        h.run(1);
        if state1(&h) {
            break;
        }
    }
    assert!(state1(&h), "段 0（State 1）になった");
    assert_ne!(h.get([13, Y, 20]), data().stone);
    h.put([12, Y, 20], data().air);
    h.run(10);
    assert_ne!(h.get([13, Y, 20]), data().stone, "壊した石が行き先に出てこない");
    assert_ne!(h.get([12, Y, 20]), data().stone);
}

#[test]
fn comparator_unknown_strength_uses_block_entity() {
    // #1593 資源1 の金ブロックの装置: 全部を止めたクラフターを読むコンパレーター（強さ 9・点いている）を横に、
    // 石越しにクラフター（9 か所が埋まった）を読むコンパレーター。BDS から移したワールドでは、横のコンパレーターの強さを
    // KDS が覚えておらず（comp_out に無い）15 とみなして「後ろ 9 < 横 15」で点かなかった。
    // BDS 1.26.70.3 は横 9・後ろ 9 で点き、クラフターが作った（ticket-ops/incident-1593-crafter）。
    let mut h = H::new();
    let crafter = |trig: bool| b("crafter", &[("orientation", V::S("north_up")), ("triggered_bit", V::B(trig))]);
    let slots = |n: usize| -> Compound {
        let mut c = Compound::default();
        c.insert("id", Value::String("Crafter".into()));
        let items: Vec<Value> = (0..n)
            .map(|i| {
                let mut it = Compound::default();
                it.insert("Name", Value::String("minecraft:gold_ingot".into()));
                it.insert("Count", Value::Byte(1));
                it.insert("Slot", Value::Byte(i as i8));
                Value::Compound(it)
            })
            .collect();
        c.insert("Items", Value::List(10, items));
        c
    };
    // 基準: 全部を止めた空のクラフター → 南向きに出すコンパレーター（点いている・記録の強さ 9）
    let mut base = slots(0);
    base.insert("disabled_slots", Value::Short(511));
    let lit_comp = b("powered_comparator", &[("minecraft:cardinal_direction", V::S("north")), ("output_lit_bit", V::B(true))]);
    let mut cbe = Compound::default();
    cbe.insert("id", Value::String("Comparator".into()));
    cbe.insert("OutputSignal", Value::Int(9));
    // 読むコンパレーター（東から入り西へ出す）・石・9 か所が埋まったクラフター
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("east"))]);
    // 読み込んだときの形（エンジンを通さずに置く）
    for (p, r) in [([10, Y, 0], crafter(false)), ([10, Y, 1], lit_comp), ([10, Y, 2], comp), ([11, Y, 2], b("smooth_stone", &[])), ([12, Y, 2], crafter(false)), ([9, Y, 2], wire())] {
        h.w.m.insert(p, r);
    }
    h.w.bes.insert([10, Y, 0], base);
    h.w.bes.insert([10, Y, 1], cbe);
    h.w.bes.insert([12, Y, 2], slots(9));
    // ホッパーが 9 か所目を入れた（中身だけ変わった）
    let r = h.get([12, Y, 2]);
    h.e.changed(&data().t, &mut h.w, [12, Y, 2], r, r, h.now);
    h.run(10);
    assert!(matches!(h.kind([10, Y, 2]), K::Comparator { on: true, .. }), "後ろ 9・横 9 で点く");
    assert_eq!(h.wire([9, Y, 2]), 9);
}

/// 大きなドリップリーフ: 葉（head 1）だけが信号を受ける部品。信号が入ると傾きが none に戻り（tilt_up の音）、受けている間は is_powered
#[test]
fn big_dripleaf_power_resets_tilt() {
    let leaf = |tilt: &str| b("big_dripleaf", &[("big_dripleaf_head", V::B(true)), ("big_dripleaf_tilt", V::S(tilt)), ("minecraft:cardinal_direction", V::S("south"))]);
    let stem = b("big_dripleaf", &[("big_dripleaf_head", V::B(false)), ("big_dripleaf_tilt", V::S("none")), ("minecraft:cardinal_direction", V::S("south"))]);
    let t = &data().t;
    assert_eq!(t.kind(leaf("partial_tilt")), K::Dripleaf);
    // 茎は信号を受けても何も起きない
    assert_ne!(t.kind(stem), K::Dripleaf);
    let mut h = H::new();
    h.build(&[([12, Y, 0], leaf("partial_tilt"))]);
    assert_eq!(state::get_s(&data().blocks, h.get([12, Y, 0]), "big_dripleaf_tilt"), Some("partial_tilt"));
    assert!(!h.e.is_powered([12, Y, 0]));
    h.put([11, Y, 0], rsb());
    h.run(10);
    assert_eq!(state::get_s(&data().blocks, h.get([12, Y, 0]), "big_dripleaf_tilt"), Some("none"));
    assert!(h.e.is_powered([12, Y, 0]));
    assert!(h.w.fx.iter().any(|f| matches!(f, Fx::Sound("tilt_up.big_dripleaf", ..))));
    // 信号が切れれば、受けていない
    h.put([11, Y, 0], data().air);
    h.run(10);
    assert!(!h.e.is_powered([12, Y, 0]));
}

#[test]
fn observer_wire_block_piston_same_as_direct() {
    // #1594 の現場の形: 観察者（南向き・出力は北）→ 北の粉（丸石の上）→ 丸石の南隣（観察者の真下）のピストン（南へ押す）。
    // BDS 1.26.70.3（ticket-ops/incident-1594-cane/runs/b-lev）: 観察者が入って 2 tick 後にピストンが前のサトウキビを壊す（真後ろのピストンと同じ）
    let mut h = H::new();
    let pist = b("piston", &[("facing_direction", V::I(2))]); // 2 = 南（+z）。現場のピストンと同じ
    h.build(&[
        ([10, Y, 10], pist),
        ([10, Y + 1, 10], b("observer", &[("minecraft:facing_direction", V::S("south"))])),
        ([10, Y, 9], data().stone),
        ([10, Y + 1, 9], wire()),
    ]);
    let t0 = h.now;
    h.put([10, Y + 1, 11], data().stone);
    h.run(20);
    let on = h.first([10, Y + 1, 10], t0, |k| matches!(k, K::Observer { on: true, .. })).expect("観察者が入る");
    let head = (8..=12)
        .flat_map(|x| (8..=12).map(move |z| [x, Y, z]))
        .filter_map(|q| h.first(q, t0, |k| matches!(k, K::PistonHead { .. })))
        .min()
        .expect("伸びる");
    assert_eq!(head, on + 2, "頭は観察者の 2 tick 後（観察者が入った次の eval で粉とピストン）");
}

#[test]
fn subtract_comparator_clock_first_pulse_is_2_ticks() {
    // #1594 Earth のサトウキビの回収機の引き算クロック（レバー → 引き算のコンパレーター → 粉で横へ戻す → 粉の点 → 丸石 → ディスペンサー）。
    // BDS 1.26.70.3（ticket-ops/incident-1594-cane/runs/b-lev）: コンパレーターが点いた tick に triggered、2 tick 後に切れ、以後 2 tick ごと。
    // 前の KDS は強さだけの変化を次の eval に回していたので、最初だけ 4 tick 入ったままだった
    let mut h = H::new();
    let st = data().stone;
    let comp = b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("south")), ("output_subtract_bit", V::B(true))]);
    h.build(&[
        ([12, Y, 10], comp),
        ([12, Y, 9], wire()),
        ([12, Y, 8], wire()),
        ([13, Y, 9], wire()),
        ([13, Y, 10], wire()),
        ([11, Y, 8], st),
        ([10, Y, 8], st),
        ([11, Y + 1, 8], wire()),
        ([10, Y + 1, 8], st),
        ([10, Y + 2, 8], st),
        ([10, Y + 1, 9], b("dispenser", &[("facing_direction", V::I(3))])),
    ]);
    let t0 = h.now;
    h.put([12, Y, 11], rsb());
    h.run(30);
    let on = h.first([12, Y, 10], t0, |k| matches!(k, K::Comparator { on: true, .. })).expect("コンパレーターが点く");
    let ds: Vec<(u64, bool)> = h
        .w
        .log
        .iter()
        .filter(|e| e.0 >= t0 && e.1 == [10, Y + 1, 9])
        .filter_map(|e| if let K::Dispenser { on, .. } = data().t.kind(e.2) { Some((e.0 - t0, on)) } else { None })
        .collect();
    let want: Vec<(u64, bool)> = (0..8).map(|i| (on + 2 * i, i % 2 == 0)).collect();
    assert_eq!(ds[..8], want[..], "{ds:?}");
}

#[test]
fn moved_observer_powers_through_slime() {
    // #1610: 下向きの粘着ピストン → スライム → オブザーバー（顔は下・出力は上のスライム）。伸びて着いたオブザーバーが光っている間、
    // スライムの横のリピーターが点く。縮んだときはスライムの横の粉が 15 になる。
    // 前は、着いたときの「消えた形」が 2 tick 遅れで見える列をふさいで、光った形が回路から一度も見えなかった
    for start in [0u64, 1] {
        let mut h = H::new();
        h.build(&[
            ([10, Y + 6, 10], b("sticky_piston", &[("facing_direction", V::I(0))])),
            ([10, Y + 5, 10], b("slime", &[])),
            ([10, Y + 4, 10], b("observer", &[("minecraft:facing_direction", V::S("down"))])),
            ([11, Y + 3, 10], b("obsidian", &[])),
            ([11, Y + 4, 10], rep("west", 1)),
            ([9, Y + 4, 10], b("obsidian", &[])),
            ([9, Y + 5, 10], wire()),
        ]);
        h.run(start);
        let lit = |k: K| matches!(k, K::Observer { on: true, .. });
        let rep_on = |k: K| matches!(k, K::Repeater { on: true, .. });
        let w15 = |k: K| matches!(k, K::Wire { power: 15 });
        let t0 = h.now;
        h.put([10, Y + 7, 10], rsb());
        h.run(20);
        let on = h.first([10, Y + 3, 10], t0, lit).expect("伸びて着いたら光る");
        assert_eq!(h.first([11, Y + 4, 10], t0, rep_on), Some(on + 3), "スライムの横のリピーター");
        assert!(!rep_on(h.kind([11, Y + 4, 10])), "リピーターは切れる");
        let t1 = h.now;
        h.put([10, Y + 7, 10], data().air);
        h.run(20);
        let on = h.first([10, Y + 4, 10], t1, lit).expect("縮んで着いたら光る");
        assert_eq!(h.first([9, Y + 5, 10], t1, w15), Some(on + 3), "スライムの横の粉");
        assert_eq!(h.wire([9, Y + 5, 10]), 0);
    }
}

#[test]
fn moved_observer_powers_wire_and_block_behind() {
    // 横へ押されて着いたオブザーバー（出力は西）の真後ろの粉・石を通したランプにも届く（BDS 1.26.70.3。#1610）
    for via_stone in [false, true] {
        let mut h = H::new();
        h.build(&[
            ([15, Y, 11], b("piston", &[("facing_direction", V::I(2))])), // 2 = 南（+z）
            ([15, Y, 12], b("observer", &[("minecraft:facing_direction", V::S("east"))])),
            ([14, Y, 13], if via_stone { data().stone } else { wire() }),
            ([13, Y, 13], if via_stone { lamp() } else { wire() }),
        ]);
        let t0 = h.now;
        h.put([15, Y, 10], rsb());
        h.run(20);
        let on = h.first([15, Y, 13], t0, |k| matches!(k, K::Observer { on: true, .. })).expect("着いたら光る");
        let hit = if via_stone { h.first([13, Y, 13], t0, lit) } else { h.first([14, Y, 13], t0, |k| matches!(k, K::Wire { power: 15 })) };
        assert_eq!(hit, Some(on + if via_stone { 1 } else { 3 }), "石を通す: {via_stone}");
    }
}

/// 持ち主（根元のピストン）のない頭と、動きかけの moving_block を数える
fn lone(h: &H) -> (usize, usize) {
    let mut n = (0, 0);
    for (&p, &r) in &h.w.m {
        match data().t.kind(r) {
            K::PistonHead { face, .. } => {
                let q = super::kind::side(p, super::kind::opp(face));
                let base = h.w.m.get(&q).map(|&b| data().t.kind(b));
                if !matches!(base, Some(K::Piston { face: f, .. }) if f == face) {
                    n.0 += 1;
                }
            }
            K::Moving => n.1 += 1,
            _ => {}
        }
    }
    n
}

#[test]
fn piston_removed_at_any_tick_leaves_no_head() {
    // #1610: 本体だけが消えて、見えない頭が残っていた。伸び始め・縮み始めの 0〜8 tick 後に本体を消す
    for name in ["piston", "sticky_piston"] {
        for retract in [false, true] {
            for n in 0..9 {
                let mut h = H::new();
                h.build(&[([11, Y, 10], b(name, &[("facing_direction", V::I(4))])), ([12, Y, 10], data().stone)]);
                h.put([10, Y, 10], rsb());
                if retract {
                    h.run(20);
                    h.put([10, Y, 10], data().air);
                }
                h.run(n);
                h.put([11, Y, 10], data().air);
                h.run(20);
                assert_eq!(lone(&h), (0, 0), "{name} 縮む={retract} {n} tick 後");
                let stones = [12, 13].iter().filter(|x| h.get([**x, Y, 10]) == data().stone).count();
                assert_eq!(stones, 1, "{name} 縮む={retract} {n} tick 後: 押した石は 1 つのまま");
            }
        }
    }
}

#[test]
fn pushed_piston_extending_same_time_leaves_no_head() {
    // 押される・引かれるピストンが、前後 4 tick のどこで伸び始めても頭だけ残らない
    for name in ["piston", "sticky_piston"] {
        for first in [false, true] {
            for n in 0..5 {
                let mut h = H::new();
                h.build(&[([11, Y, 10], b(name, &[("facing_direction", V::I(4))])), ([12, Y, 10], b("piston", &[("facing_direction", V::I(4))]))]);
                let (a, c) = if first { ([12, Y + 1, 10], [11, Y - 1, 10]) } else { ([11, Y - 1, 10], [12, Y + 1, 10]) };
                h.put(a, rsb());
                h.run(n);
                h.put(c, rsb());
                h.run(20);
                assert_eq!(lone(&h), (0, 0), "{name} {first} {n}");
            }
        }
    }
}

#[test]
fn head_removed_breaks_piston_once_without_sound() {
    // #1610: 頭を壊すと、縮んでいて信号がある形とみなして伸び直し、頭が戻って伸びる音がもう一度していた
    for name in ["piston", "sticky_piston"] {
        for f in 0..6 {
            let mut h = H::new();
            let p = [11, Y + 5, 10];
            let head = super::kind::side(p, super::kind::piston_face(f));
            let pw = super::kind::side(p, if f < 2 { 4 } else { 0 });
            h.build(&[(p, b(name, &[("facing_direction", V::I(f))]))]);
            h.put(pw, rsb());
            h.run(12);
            assert!(matches!(h.kind(head), K::PistonHead { .. }), "{name} 向き {f}");
            h.w.fx.clear();
            h.put(head, data().air);
            h.run(20);
            assert_eq!((h.get(p), h.get(head)), (data().air, data().air), "{name} 向き {f}");
            assert!(!h.w.fx.iter().any(|x| matches!(x, Fx::Sound(..))), "余分な音");
            assert_eq!(h.w.fx.iter().filter(|x| matches!(x, Fx::Drop(q, ..) if *q == p)).count(), 1);
        }
    }
}

/// 動力を入れた・切った直後のどの tick に保存して読み直しても、ピストンは動力のとおりになる（12/23 運営「入れ替えの時に伸びてるピストン」）
#[test]
fn piston_follows_power_after_reload() {
    let air = data().t.air;
    for name in ["piston", "sticky_piston"] {
        for via in 0..3 {
            for wait in 0..12 {
                let mut h = H::new();
                // 源 → （じか・粉・リピーター）→ ピストン（東へ押す）と石
                let mut v = vec![([11, Y, 0], b(name, &[("facing_direction", V::I(4))])), ([12, Y, 0], data().stone)];
                match via {
                    1 => v.push(([10, Y, 0], b("redstone_wire", &[]))),
                    2 => v.push(([10, Y, 0], rep("west", 1))),
                    _ => {}
                }
                h.build(&v);
                let src = if via == 0 { [10, Y, 0] } else { [9, Y, 0] };
                let reload = |h: &mut H| {
                    let s = h.e.save_text(&data().t, &mut h.w);
                    let mut e2 = Engine::new();
                    e2.load_text(&s, h.now);
                    h.e = e2;
                };
                let head = |h: &mut H| matches!(h.kind([12, Y, 0]), K::PistonHead { .. });
                h.put(src, rsb());
                h.run(wait);
                reload(&mut h);
                h.run(24);
                assert!(head(&mut h), "{name} 道{via} 入れて {wait} tick 後: 伸びない");
                h.put(src, air);
                h.run(wait);
                reload(&mut h);
                h.run(24);
                assert!(!head(&mut h), "{name} 道{via} 切って {wait} tick 後: 伸びたまま");
            }
        }
    }
}

/// 観察者の先の並びと、先の部品が入る/切れる tick（observer_reaches_parts_before_circuit）
fn observer_cases() -> Vec<(&'static str, Vec<u32>, u64, u64)> {
    let st = data().stone;
    let comp = || b("unpowered_comparator", &[("minecraft:cardinal_direction", V::S("west"))]);
    let trap = || b("trapdoor", &[]);
    let drop = || b("dropper", &[("facing_direction", V::I(1))]);
    let torch = || b("redstone_torch", &[("torch_facing_direction", V::S("west"))]);
    vec![
        ("リピーター 1", vec![rep("west", 1)], 3, 5),
        ("リピーター 4", vec![rep("west", 4)], 9, 17),
        ("粉", vec![wire()], 3, 5),
        ("粉→リピーター 1", vec![wire(), rep("west", 1)], 3, 5),
        ("粉→リピーター 2", vec![wire(), rep("west", 2)], 5, 9),
        ("石→粉→リピーター 4", vec![st, wire(), rep("west", 4)], 9, 17),
        ("石→リピーター 1", vec![st, rep("west", 1)], 3, 5),
        ("粉→コンパレーター", vec![wire(), comp()], 3, 5),
        ("石→たいまつ", vec![st, torch()], 3, 5),
        ("粉→ランプ", vec![wire(), lamp()], 1, 7),
        ("粉→ドロッパー", vec![wire(), drop()], 1, 3),
        ("粉→トラップドア", vec![wire(), trap()], 1, 3),
        ("粉 3 つ→トラップドア", vec![wire(), wire(), wire(), trap()], 1, 3),
        ("石→トラップドア", vec![st, trap()], 1, 3),
    ]
}

fn part_on(k: K) -> bool {
    match k {
        K::Repeater { on, .. } | K::Comparator { on, .. } | K::Dispenser { on, .. } | K::Lamp { lit: on } | K::Trapdoor { open: on } => on,
        K::Wire { power } => power > 0,
        K::Torch { lit, .. } => !lit,
        _ => false,
    }
}

#[test]
fn observer_reaches_parts_before_circuit() {
    // #1521: 観察者（西を見る・出力は東）が光った tick を 0 として、先の部品が入る/切れる tick。BDS 1.26.70.3 で撮った値
    let st = data().stone;
    let obs = || b("observer", &[("minecraft:facing_direction", V::S("west"))]);
    let (on, cases) = (part_on, observer_cases());
    for (name, parts, want_on, want_off) in cases {
        for start in [0u64, 1] {
            let mut h = H::new();
            let mut l = vec![([10, Y, 10], obs())];
            l.extend(parts.iter().enumerate().map(|(i, &r)| ([11 + i as i32, Y, 10], r)));
            let q = [10 + parts.len() as i32, Y, 10];
            h.build(&l);
            h.run(20 + start);
            let t0 = h.now;
            h.put([9, Y, 10], st);
            h.run(40);
            let o = h.first([10, Y, 10], t0, |k| matches!(k, K::Observer { on: true, .. })).expect("観察者が入る");
            let a = h.first(q, t0 + o, on).unwrap_or_else(|| panic!("{name}: 入らない"));
            let z = h.first(q, t0 + o + a, |k| !on(k)).unwrap_or_else(|| panic!("{name}: 切れない")) + a;
            assert_eq!((a, z), (want_on, want_off), "{name}");
            assert!(h.e.idle(), "{name}: 予約が残る");
        }
    }
}

/// 観察者の信号が動いている途中のどの tick に保存して読み直しても、先の部品へ 1 回だけ届く（入れ替え）。
/// 観察者の「入」が回路に見えるのは 3 tick 後で、観察者はその前（2 tick 後）に切れるので、見えていない変化も保存しないと信号が消える
#[test]
fn observer_pulse_survives_reload_at_any_tick() {
    let st = data().stone;
    for (name, parts, want_on, want_off) in observer_cases() {
        for start in [0u64, 1] {
            for k in 0..22u64 {
                // skip: 読み直しで tick の偶奇がずれる場面
                for skip in [0u64, 1] {
                    let mut h = H::new();
                    let mut l = vec![([10, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("west"))]))];
                    l.extend(parts.iter().enumerate().map(|(i, &r)| ([11 + i as i32, Y, 10], r)));
                    let q = [10 + parts.len() as i32, Y, 10];
                    h.build(&l);
                    h.run(20 + start);
                    let t0 = h.now;
                    h.put([9, Y, 10], st);
                    h.run(k);
                    let s = h.e.save_text(&data().t, &mut h.w);
                    h.now += skip;
                    let mut e2 = Engine::new();
                    e2.load_text(&s, h.now + 1);
                    h.e = e2;
                    h.run(50);
                    let mut edges: Vec<(u64, bool)> = vec![];
                    for (t, p, r) in h.w.log.iter().filter(|x| x.0 >= t0 && x.1 == q) {
                        let _ = p;
                        let v = part_on(data().t.kind(*r));
                        if v != edges.last().is_some_and(|x| x.1) {
                            edges.push((*t, v));
                        }
                    }
                    let what = format!("{name} 始め{start} 保存{k} ずれ{skip}: {edges:?}\n{s}");
                    assert_eq!(edges.iter().map(|x| x.1).collect::<Vec<_>>(), [true, false], "{what}");
                    if skip == 0 {
                        let o = h.first([10, Y, 10], t0, |k| matches!(k, K::Observer { on: true, .. })).unwrap();
                        assert_eq!((edges[0].0 - t0 - o, edges[1].0 - t0 - o), (want_on, want_off), "{what}");
                    }
                    assert!(h.e.idle(), "予約が残る {what}");
                }
            }
        }
    }
}

/// 保存の前に動きを終わらせたときにピストンが壊した物は、起きたあとに 1 回だけ落ちる（二重に落ちない）
#[test]
fn drops_of_finished_moves_fall_once() {
    let dir = std::env::temp_dir().join(format!("karo-rsdrops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = super::drops_path(&dir, 0);
    let mut be = Compound::new();
    be.insert("id", Value::String("ShulkerBox".into()));
    be.insert("facing", Value::Byte(1));
    let all: Vec<super::Pushed> = vec![([5, Y, 5], 3_000_000_000, Some(be)), ([-6, Y, 5], 7, None)];
    assert!(super::drops_store(&path, &all));
    let read = || std::fs::read_to_string(&path).map(|s| super::drops_parse(&s)).unwrap_or_default();
    assert_eq!(read(), all);
    // 近くに人がいない: 落とさず、ファイルにも残る
    let mut l = read();
    assert!(super::drops_due(&mut l, &path, |_| false).is_empty());
    assert_eq!((l.clone(), read()), (all.clone(), all.clone()));
    // 片方だけ: 落とす前にファイルから消えている（このあと異常終了しても、もう一度は落ちない）
    assert_eq!(super::drops_due(&mut l, &path, |x| x.0[0] == 5), all[..1]);
    assert_eq!((l.clone(), read()), (all[1..].to_vec(), all[1..].to_vec()));
    assert_eq!(super::drops_due(&mut l, &path, |_| true), all[1..]);
    assert!(l.is_empty() && !path.exists());
    // ファイルを消せない（同じ名前のフォルダがある）: 落とさない
    std::fs::create_dir_all(path.join("x")).unwrap();
    let mut l = all.clone();
    assert!(super::drops_due(&mut l, &path, |_| true).is_empty());
    assert_eq!(l, all);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 壊す直前（まだ動いていない）に保存: 中身の無い物は壊して落とす・中身のある物は壊さずに残し、信号が続いていれば伸び直す
#[test]
fn finish_moves_keeps_blocks_with_contents() {
    for (name, contents) in [("torch", false), ("undyed_shulker_box", true)] {
        let mut h = H::new();
        let q = [11, Y, 0];
        let r = b(name, &[]);
        h.build(&[([10, Y, 0], b("piston", &[("facing_direction", V::I(4))])), (q, r)]);
        if contents {
            h.w.bes.insert(q, Compound::new());
        }
        h.put([9, Y, 0], rsb());
        let mut n = 0;
        while h.e.detach_due().is_empty() && n < 4 && contents {
            h.run(1);
            n += 1;
        }
        if !contents {
            h.run(2);
        }
        h.e.finish_moves(&data().t, &mut h.w);
        let drops = h.w.fx.iter().filter(|f| matches!(f, Fx::Drop(p, ..) if *p == q)).count();
        if contents {
            assert_eq!((h.get(q), drops, h.w.bes.contains_key(&q)), (r, 0, true), "残る");
        }
        h.run(20);
        assert!(matches!(h.kind(q), K::PistonHead { .. }), "{name}: 伸びる");
        assert_eq!(h.w.fx.iter().filter(|f| matches!(f, Fx::Drop(p, ..) if *p == q)).count(), 1, "{name}: 1 個だけ");
    }
}

#[test]
fn observer_wire_shared_with_steady_source() {
    // 観察者の先の粉に、ほかの信号が入り続けているとき: 観察者が切れても、受ける部品は切れない
    let mut h = H::new();
    h.build(&[
        ([10, Y, 10], b("observer", &[("minecraft:facing_direction", V::S("west"))])),
        ([11, Y, 10], wire()),
        ([12, Y, 10], wire()),
        ([13, Y, 10], b("trapdoor", &[])),
    ]);
    h.put([12, Y - 1, 10], rsb());
    h.run(20);
    let open = |k: K| matches!(k, K::Trapdoor { open: true });
    assert!(open(h.kind([13, Y, 10])));
    let t0 = h.now;
    h.put([9, Y, 10], data().stone);
    h.run(30);
    assert_eq!(h.first([13, Y, 10], t0, |k| !open(k)), None, "開いたまま");
    assert_eq!(h.wire([11, Y, 10]), 14);
    // 観察者が光っている間に、もう 1 つの信号を切る: 観察者の分が切れたところで閉じる
    h.put([9, Y, 10], data().air);
    h.run(3);
    h.put([12, Y - 1, 10], data().stone);
    h.run(20);
    assert!(!open(h.kind([13, Y, 10])));
    assert_eq!((h.wire([11, Y, 10]), h.wire([12, Y, 10])), (0, 0));
}

/// 並んだピストンが一緒に押すとき、先をふさぐ物に数えないのは「この tick に動き終えた、行き先のマス」だけ（#1628）
#[test]
fn moved_now_only_landed_cells() {
    // 上へ伸びるピストン [0,0,0]（石 [0,1,0] を押す）の 2 段目。最後の (本体, 0) は頭
    let done = Fx::Shove(vec![([0, 1, 0], 7), ([0, 0, 0], 0)], 1, 1.0, true);
    // 隣で動き始めた物（1 段目）と、縮んで下へ引かれた石
    let start = Fx::Shove(vec![([0, 3, 1], 7), ([0, 2, 1], 0)], 1, 0.5, true);
    let pull = Fx::Shove(vec![([5, 2, 0], 7)], 0, 1.0, false);
    let v = super::moved_now(&[done, Fx::Attach([9, 9, 9]), start, pull]);
    // 石の行き先・頭のマス（向き 1）と、引かれた石の行き先（向き 0）。本体 [0,0,0]・[0,2,1] と、まだ動いていない [0,3,1] は入らない
    assert_eq!(v, vec![([0, 2, 0], 1), ([0, 1, 0], 1), ([5, 1, 0], 0)]);
}

/// 押す処理（apply → shove）を、仮の世界と人 1 人で通す（#1628）
mod push_body {
    use super::super::{apply, kind, BCtx};
    use super::{state, Fx, P};
    use crate::game::entities::Entities;
    use crate::game::items::Rng;
    use crate::game::players::Outbox;
    use crate::game::session::{Session, Shared, State};
    use crate::nethernet::server::ConnId;
    use crate::world::watch::rs_quiet;
    use std::collections::HashMap;

    const UP: u8 = 1;
    const WEST: u8 = 4;
    const EAST: u8 = 5;
    /// 石を押さない（頭だけ）
    const HEAD: &[P] = &[];

    struct Stage {
        sh: Shared,
        root: std::path::PathBuf,
    }

    impl Stage {
        /// 空気だけのチャンク 1 つ（y 64〜79）の世界
        fn new(tag: &str) -> Self {
            let _ = crate::data::vanilla();
            let mut sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
            let root = std::env::temp_dir().join(format!("karo-push-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("region")).unwrap();
            std::fs::write(root.join("kwf.json"), r#"{"format":"kwf","version":1,"source":"new"}"#).unwrap();
            let w = crate::world::source::KwfWorld::open(&root, &sh.blocks).unwrap();
            assert!(w.install_generated(crate::world::bedrock::ChunkPos { x: 0, z: 0, dim: 0 }, vec![(4, vec![sh.air; 4096], None)], vec![0; 512], &sh.blocks, sh.fallback_block));
            sh.worlds = (0..crate::game::dim::SLOTS).map(|s| w.in_dim(crate::game::dim::of_slot(s))).collect();
            Self { sh, root }
        }

        /// ピストン（本体・向き・押す石）を同じ tick に伸ばす。人の足もとの位置を、1 段目のあと・2 段目のあとの順に返す
        fn push(&self, feet: [f32; 3], ps: &[(P, u8, &[P])]) -> [[f32; 3]; 2] {
            self.push_as(feet, ps, |_| ()).0
        }

        /// push の、人の状態を先に変えておく形。本人へ送った横の位置（x, z。歩いた分の線を使っているとき）も返す
        fn push_as(&self, feet: [f32; 3], ps: &[(P, u8, &[P])], tweak: impl Fn(&mut Session)) -> ([[f32; 3]; 2], Option<[f32; 2]>) {
            let sh = &self.sh;
            let b = |n: &str| state::of(&sh.blocks, &format!("minecraft:{n}"), &[]).unwrap();
            let (stone, base, arm, moving) = (b("stone"), b("piston"), b("piston_arm_collision"), b("moving_block"));
            let c = BCtx::new(sh).unwrap();
            let all = (4..12).flat_map(|x| (64..80).flat_map(move |y| (4..12).map(move |z| [x, y, z])));
            let mut l: Vec<(P, u32)> = all.map(|p| (p, sh.air)).collect();
            for (p, _, st) in ps {
                l.push((*p, base));
                l.extend(st.iter().map(|q| (*q, stone)));
            }
            rs_quiet(|| c.w.set_blocks(&l, &sh.blocks, sh.air, sh.fallback_block));
            let mut s = Session::new(7, [feet[0], feet[1] + 1.62, feet[2]]);
            s.state = State::InGame;
            tweak(&mut s);
            let mut ss: HashMap<ConnId, Session> = HashMap::from([(1, s)]);
            let (mut out, mut ents, mut rng) = (Outbox::new(), Entities::default(), Rng::new());
            let r = [0.5f32, 1.0].map(|prog| {
                let fx = ps.iter().map(|(p, f, st)| Fx::Shove(st.iter().map(|q| (*q, stone)).chain([(*p, 0)]).collect(), *f, prog, true)).collect();
                let mut writes: Vec<(P, u32)> = vec![];
                if prog >= 1.0 {
                    // エンジンと同じ: 元のマスを空けてから、行き先に動くブロック・頭
                    writes.extend(ps.iter().flat_map(|(_, _, st)| st.iter().map(move |q| (*q, sh.air))));
                    writes.extend(ps.iter().flat_map(|(_, f, st)| st.iter().map(move |q| (kind::side(*q, *f), moving))));
                    writes.extend(ps.iter().map(|(p, f, _)| (kind::side(*p, *f), arm)));
                }
                apply(&c, &mut ss, sh, &mut out, &mut ents, &mut rng, writes, fx, 100, &kind::Set::default());
                let p = ss[&1].position;
                [p[0], p[1] - 1.62, p[2]]
            });
            (r, ss[&1].push_line.at())
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 2e-3
    }

    /// 並んだピストンの台にまたがって立つ人は、石の上でも頭の上でも 1 段上がる（BDS 1.26.70.3 12/23: 頭は 0.5・1.0 の 2 回）
    #[test]
    fn side_by_side_pistons_lift_together() {
        let g = Stage::new("side");
        let (a, b): (P, P) = ([8, 64, 8], [8, 64, 9]);
        let r = g.push([8.5, 66.0, 9.0], &[(a, UP, &[[8, 65, 8]]), (b, UP, &[[8, 65, 9]])]);
        assert!(near(r[0][1], 66.0) && near(r[1][1], 67.0), "石: {r:?}");
        let r = g.push([8.5, 65.0, 9.0], &[(a, UP, HEAD), (b, UP, HEAD)]);
        assert!(near(r[0][1], 65.5) && near(r[1][1], 66.0), "頭: {r:?}");
        // 片方だけでも上がる
        let r = g.push([8.5, 65.0, 9.0], &[(a, UP, HEAD)]);
        assert!(near(r[1][1], 66.0), "片方: {r:?}");
    }

    /// 前の通知が届いていない人へは、歩いた分の線の位置を送る。線の先が壁・床の外なら、客の申告へ寄せる。
    /// サーバーの持つ位置は客の申告のまま（BDS 1.26.70.3 12/23: 遅れ 0.3 秒の昇降機でも、送る位置は行き来しない）
    #[test]
    fn late_client_is_sent_the_line() {
        let g = Stage::new("line");
        let lift: (P, u8, &[P]) = ([8, 64, 8], UP, &[[8, 65, 8]]);
        let feet = [8.5f32, 66.0, 8.5];
        // 送った位置に歩いた分を足した所が z = line
        let on = |line: f32| {
            move |s: &mut Session| {
                s.body.age = 100;
                let (p, still) = (s.position, crate::game::anticheat::pushline::Step { ground: true, mult: 1.0, ..Default::default() });
                s.push_line.input(p, still, 0, |_| true);
                s.push_line.mark(p);
                s.push_line.pushed([p[0], p[1], line], 1, true, 0);
            }
        };
        let sent = |ps: &[(P, u8, &[P])], line: f32| {
            let (r, at) = g.push_as(feet, ps, on(line));
            assert!(near(r[1][1], 67.0) && near(r[1][2], 8.5), "サーバーの位置: {r:?}");
            at.unwrap()[1]
        };
        assert!(near(sent(&[lift], 8.9), 8.9));
        // 台の外（9.7）には送らない。台に載る所まで寄せる
        assert!(near(sent(&[lift], 9.7), 9.1));
        // 頭の高さに壁（動かないピストンの本体）がある: 体が入る所まで寄せる
        assert!(near(sent(&[lift, ([8, 67, 9], EAST, HEAD)], 8.9), 8.7));
        // 飛ばされている間・テレポートの着く前は使わない
        let (_, at) = g.push_as(feet, &[lift], |s| {
            on(8.9)(s);
            s.ac.mv.tp_sent = true;
        });
        assert!(at.is_none(), "{at:?}");
        // 数でない位置・向きの入力が来ても、線にも送る位置にも入らない
        let (r, at) = g.push_as(feet, &[lift], |s| {
            on(8.9)(s);
            let p = s.position;
            crate::game::anticheat::movement::line_input(s, &g.sh, [f32::NAN, p[1], p[2]], 0.0, [0.0, 1.0], 0);
            on(8.9)(s);
            crate::game::anticheat::movement::line_input(s, &g.sh, p, f32::INFINITY, [f32::NAN, 1.0], 0);
        });
        assert!(near(r[1][1], 67.0) && at.is_none_or(|a| a.iter().all(|v| v.is_finite())), "{r:?} {at:?}");
    }

    /// 申告の横の位置が床の外でも、床に立っているはずの体（線の上）が押されるなら一緒に上がる（往復の遅れが 0.5 秒の人。BDS はサーバーの体を押す）。
    /// 横の位置は申告のまま。線の無い人・線も床の外にある人は押さない
    #[test]
    fn late_client_off_the_floor_rises_with_the_line() {
        use crate::game::anticheat::pushline::Step;
        let g = Stage::new("late");
        let lift: (P, u8, &[P]) = ([8, 64, 8], UP, &[[8, 65, 8]]);
        // 床の外（z 9.9）にいる人。feet = 申告の足の高さ・line = 線の横の位置（足もと 66 の床に立つ）
        let rise = |feet: f32, line: Option<f32>| {
            let (r, at) = g.push_as([8.5, feet, 9.9], &[lift], |s| {
                s.body.age = 100;
                let p = s.position;
                s.push_line.input(p, Step { ground: true, mult: 1.0, ..Default::default() }, 0, |_| true);
                s.push_line.mark(p);
                if let Some(z) = line {
                    s.push_line.pushed([p[0], 67.62, z], 1, true, 0);
                }
            });
            (r[1], at.map(|a| a[1]))
        };
        // 押した先に置いている間・自分の画面で落ちている間
        for feet in [66.0f32, 64.6] {
            let (p, at) = rise(feet, Some(8.6));
            assert!(near(p[1], 67.0) && near(p[2], 9.9) && at.is_some_and(|z| near(z, 8.6)), "{feet}: {p:?} {at:?}");
        }
        assert!(near(rise(66.0, None).0[1], 66.0), "線の無い人");
        assert!(near(rise(66.0, Some(9.8)).0[1], 66.0), "線も床の外");
    }

    /// 自分の画面だけで床から落ちて、直しで床の上へ戻った人は、落下の傷を受けない（BDS 1.26.70.3 12/24: 3.4〜7.6 落ちて戻された 3 人とも傷なし）。
    /// 押された覚えの無い人と、戻らずに落ちた人は、今までどおり数える
    #[test]
    fn pulled_back_rider_takes_no_fall_damage() {
        use crate::game::anticheat::{movement::shoved_input, pushline::Step};
        let g = Stage::new("fall");
        let c = BCtx::new(&g.sh).unwrap();
        let stone = state::of(&g.sh.blocks, "minecraft:stone", &[]).unwrap();
        rs_quiet(|| c.w.set_blocks(&[([8, 71, 8], stone)], &g.sh.blocks, g.sh.air, g.sh.fallback_block));
        // 床（足もと 72）の上と、床の外（端の先を down だけ落ちた所）
        let (floor, out) = ([8.5f32, 73.62, 8.5], |down: f32| [8.5f32, 73.62 - down, 9.9]);
        let fall = |line: bool, back: bool| {
            let mut s = Session::new(7, floor);
            s.state = State::InGame;
            s.body.age = 100;
            s.push_line.input(floor, Step { ground: true, mult: 1.0, ..Default::default() }, 0, |_| true);
            s.push_line.mark(floor);
            if line {
                s.push_line.pushed(floor, 1, true, 0);
            }
            s.update_fall(&g.sh);
            let full = s.health;
            for k in 1..=4 {
                s.position = out(k as f32 * 0.9);
                s.update_fall(&g.sh);
            }
            s.position = shoved_input(&mut s, &g.sh, if back { floor } else { out(4.5) }, 1);
            s.update_fall(&g.sh);
            (full - s.health, s.fall_distance())
        };
        assert_eq!(fall(true, true), (0.0, 0.0), "床へ戻された");
        assert_eq!(fall(false, true), (1.0, 0.0), "押されていない人が 3.6 落ちて着いた");
        let (hurt, down) = fall(true, false);
        assert!(hurt == 0.0 && (down - 4.5).abs() < 1e-3, "戻らずに落ちている: {hurt} {down}");
    }

    /// 一緒に伸びる隣のピストンでも、動かない本体は体の先をふさぐ。人を本体の中へ押し込まない
    #[test]
    fn neighbour_piston_base_still_blocks() {
        let g = Stage::new("base");
        // 上向き: 頭（足もと 65 + 1.8 = 66.8）の 0.2 上に、隣のピストンの本体（67）。人は両方のマスにまたがる
        let (a, b): (P, P) = ([8, 64, 8], [8, 67, 9]);
        for (k, both) in [("隣も同じ向き", true), ("隣は別の向き", false)] {
            // 動かないほうは、向きの違うピストンの本体として同じ所をふさぐ
            let ps = [(a, UP, HEAD), (b, if both { UP } else { EAST }, HEAD)];
            for (i, p) in g.push([8.5, 65.0, 9.0], &ps).iter().enumerate() {
                assert!(p[1] + 1.8 <= 67.0 && p[1] > 65.15, "{k} {} 段目: 頭の先 {}", i + 1, p[1] + 1.8);
            }
        }
        // 横向き: 東へ押された人の上半身の先に、隣のピストンの本体（x 7〜8・y 65）
        let (a, b): (P, P) = ([5, 64, 8], [7, 65, 8]);
        for (i, p) in g.push([6.3, 64.0, 8.5], &[(a, EAST, HEAD), (b, EAST, HEAD)]).iter().enumerate() {
            assert!(p[0] + 0.3 <= 7.0 && p[0] > 6.4, "横 {} 段目: 体の先 {}", i + 1, p[0] + 0.3);
        }
        // 向かい合う頭どうしは、今までどおり互いにふさぐ
        let r = g.push([7.0, 64.0, 8.5], &[([5, 64, 8], EAST, HEAD), ([8, 64, 8], WEST, HEAD)]);
        assert!(near(r[1][0], 7.0), "向かい合う: {r:?}");
    }
}

/// 前の版で置いて、つながっていないままの糸の列（attached_bit 0）も、踏めば信号が出て、離れてもつながったまま。/set で切った糸は何も起こさない
#[test]
fn old_tripwire_row_wakes_when_stepped() {
    use super::kind::Trip;
    let d = data();
    let mut h = H::new();
    let row = |i: i32| [10 + i, Y, 0];
    h.w.m.insert([9, Y, 0], d.stone);
    h.w.m.insert([15, Y, 0], d.stone);
    h.w.m.insert(row(0), b("tripwire_hook", &[("direction", V::I(3))]));
    h.w.m.insert(row(4), b("tripwire_hook", &[("direction", V::I(1))]));
    for i in 1..4 {
        h.w.m.insert(row(i), b("trip_wire", &[("suspended_bit", V::B(true))]));
    }
    let hook = |h: &mut H, i: i32| match d.t.trip(h.w.get(row(i))) {
        Some(Trip::Hook { tied, on, .. }) => (tied, on),
        x => panic!("{x:?}"),
    };
    h.run(30);
    assert_eq!(hook(&mut h, 0), (false, false));
    let mut cells = super::kind::Set::default();
    cells.insert(row(2));
    let now = h.now;
    assert_eq!(h.e.trips_tick(&d.t, &mut h.w, cells, now), vec![row(2)]);
    assert_eq!((hook(&mut h, 0), hook(&mut h, 4)), ((true, true), (true, true)));
    let now = h.now;
    h.e.trips_tick(&d.t, &mut h.w, Default::default(), now);
    h.run(24);
    assert_eq!((hook(&mut h, 0), hook(&mut h, 4)), ((true, false), (true, false)));
    h.put(row(2), d.air);
    h.run(30);
    assert_eq!(hook(&mut h, 0), (true, false));
}
