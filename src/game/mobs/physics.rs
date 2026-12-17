//! モブの体の動き: ブロックの箱（Tables.blocks の boxes）との当たり判定・重力・摩擦・水の中・段差を登る。
//! 値は Java/Bedrock の歩くモブと同じ（重力 0.08・空気 0.98・地面の摩擦 0.6×0.91・段差 0.6・ジャンプ 0.42）。
//! ブロックは Terrain で 1 tick の間だけ覚える（同じブロックを何度も読まない）。

use crate::game::session::Shared;
use crate::game::survival::Kind;
use std::cell::{Cell, RefCell};

thread_local! {
    /// 行動パックの is_collidable のモブの箱 (次元, runtime id, 箱)。ほかのモブはこの上に立ち、横はぶつかる（custom_ai::world_tick が毎 tick 作る）
    pub static SOLIDS: RefCell<Vec<(i32, u64, [f32; 6])>> = const { RefCell::new(Vec::new()) };
    /// 今動かしているモブ (次元, runtime id)。i32::MIN のときは SOLIDS を見ない（落ちるブロック・TNT）
    pub static CUR: Cell<(i32, u64)> = const { Cell::new((i32::MIN, 0)) };
}

/// 1 tick の間のブロックの写し。
#[derive(Default)]
pub struct Terrain {
    /// 読んだブロックの覚え（tick をまたいで持つ。変わった所だけ sync で忘れる）
    memo: crate::game::redstone::kind::Map<[i32; 3], u32>,
    /// 1 層目が水でないマスの「中が水か」（昆布・海草・2 層目が水）の覚え。memo と一緒に忘れる
    wet: crate::game::redstone::kind::Map<[i32; 3], bool>,
    /// 列ごとの「空をさえぎるいちばん上のブロック」の y（日光・空の光）。ときどき消す
    sky: crate::game::redstone::kind::Map<(i32, i32), i32>,
    pub reads: u64,
    /// ワールドの変化をどこまで見たか（None なら次の sync で全部忘れる）
    seen: Option<u64>,
    buf: Vec<[i32; 3]>,
}

const FULL: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];

impl Terrain {
    pub fn clear(&mut self) {
        self.memo.clear();
        self.wet.clear();
        self.seen = None;
    }

    /// 1 tick の始め: 前の tick から変わったブロックだけ忘れる（w はこの覚えの次元のワールド）
    pub fn sync(&mut self, w: Option<&crate::world::source::KwfWorld>) {
        let Some(w) = w else { return };
        // 膨らみすぎたら全部忘れる（遠くへ行ったモブの跡など）
        if self.memo.len() > 300_000 {
            self.clear();
        }
        match self.seen {
            Some(seq) => {
                self.buf.clear();
                match w.edits_since(seq, &mut self.buf) {
                    Some(n) => {
                        for p in self.buf.iter() {
                            self.memo.remove(p);
                            self.wet.remove(p);
                            self.sky.remove(&(p[0], p[2]));
                        }
                        self.seen = Some(n);
                    }
                    None => {
                        self.memo.clear();
                        self.wet.clear();
                        self.sky.clear();
                        self.buf.clear();
                        self.seen = Some(w.edit_seq());
                    }
                }
            }
            None => {
                self.memo.clear();
                self.wet.clear();
                self.buf.clear();
                self.seen = Some(w.edit_seq());
            }
        }
    }
    /// 直前の sync で分かった、前の tick から変わったブロック（全部忘れたときは空）
    pub fn edited(&self) -> &[[i32; 3]] {
        &self.buf
    }
    pub fn clear_sky(&mut self) {
        self.sky.clear();
    }
    pub fn block(&mut self, sh: &Shared, p: [i32; 3]) -> u32 {
        if let Some(&h) = self.memo.get(&p) {
            return h;
        }
        self.reads += 1;
        let h = match sh.world() {
            Some(w) => w.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air),
            // 平らな地面（KARO_WORLD なし）
            None => sh.flat.iter().find(|(y, _)| *y == p[1]).map(|x| x.1).unwrap_or(sh.air),
        };
        self.memo.insert(p, h);
        h
    }
    /// 当たり判定の箱（0〜1 の座標）。
    pub fn boxes<'a>(&mut self, sh: &'a Shared, p: [i32; 3]) -> &'a [[f32; 6]] {
        let h = self.block(sh, p);
        if h == sh.air {
            return &[];
        }
        match sh.tables.blocks.get(&h) {
            Some(b) => &b.boxes,
            None => &FULL,
        }
    }
    pub fn kind(&mut self, sh: &Shared, p: [i32; 3]) -> Option<Kind> {
        let h = self.block(sh, p);
        sh.body.kinds.get(&h).copied()
    }
    /// 水の中のマス。1 層目が水のほか、昆布・海草（2 層目が無くても水の中）と、2 層目が水のブロック（水を含んだ階段・サンゴなど）も水。
    /// 前は 1 層目しか見ず、昆布・海草の生えた海の底を陸と見て、クモなど陸の敵が海の底に湧いて浮いてきた（12/16 運営: 資源4 の海の真ん中にクモ）
    pub fn is_water(&mut self, sh: &Shared, p: [i32; 3]) -> bool {
        let h = self.block(sh, p);
        if matches!(sh.body.kinds.get(&h), Some(Kind::Water(_))) {
            return true;
        }
        if h == sh.air {
            return false;
        }
        if let Some(&v) = self.wet.get(&p) {
            return v;
        }
        let v = sh.blocks.by_hash(h).is_some_and(|b| matches!(b.name.as_str(), "minecraft:kelp" | "minecraft:seagrass"))
            || sh.world().and_then(|w| w.layers_at(p, &sh.blocks, sh.air, sh.fallback_block)).is_some_and(|(_, l1)| matches!(sh.body.kinds.get(&l1), Some(Kind::Water(_))));
        self.wet.insert(p, v);
        v
    }
    /// 体が通れる（箱が無く、溶岩・火でない）。
    pub fn passable(&mut self, sh: &Shared, p: [i32; 3]) -> bool {
        self.boxes(sh, p).is_empty() && !matches!(self.kind(sh, p), Some(Kind::Lava | Kind::Fire(_) | Kind::Campfire(_) | Kind::Cactus | Kind::SweetBerry(_)))
    }
    /// 上に立てる（箱の上面が 0.5 より上で、危なくない）。
    pub fn standable(&mut self, sh: &Shared, p: [i32; 3]) -> bool {
        let top = self.boxes(sh, p).iter().map(|b| b[4]).fold(0.0f32, f32::max);
        top >= 0.5 && !matches!(self.kind(sh, p), Some(Kind::Magma | Kind::Cactus | Kind::Campfire(_)))
    }
    /// 空をさえぎる、いちばん上のブロックの y（無ければ -65）。光の通るブロック（diffuse が 0）は数えない。
    pub fn sky_top(&mut self, sh: &Shared, x: i32, z: i32) -> i32 {
        if let Some(&y) = self.sky.get(&(x, z)) {
            return y;
        }
        let mut top = -65;
        if let Some(w) = sh.world() {
            // チャンクの 256 列をまとめて（サブチャンクの palette から。1 列ずつ上から block_at で下りると数百回読むので）
            let air = sh.air;
            // 昆布・海草は表では光を通す（diffuse 0）が、中は水なので水と同じに止める（海面まで伸びた昆布の列で、空が海の底まで抜けていた）
            let mut stops = |h: u32| h != air && (sh.tables.blocks.get(&h).is_none_or(|b| b.diffuse.is_none_or(|d| d > 0)) || sh.blocks.by_hash(h).is_some_and(|b| matches!(b.name.as_str(), "minecraft:kelp" | "minecraft:seagrass")));
            if let Some(tops) = w.column_tops(x >> 4, z >> 4, &mut stops, &sh.blocks, sh.fallback_block) {
                let (bx, bz) = (x & !15, z & !15);
                for (i, &t) in tops.iter().enumerate() {
                    let y = if t == i16::MIN { -65 } else { (t as i32).max(-65) };
                    self.sky.insert((bx + (i as i32 >> 4), bz + (i as i32 & 15)), y);
                }
                return self.sky[&(x, z)];
            }
            if let Some(t) = w.top_y(x, z, &sh.blocks, sh.air, sh.fallback_block) {
                // 上から、光を止めるブロックまで下りる
                let mut y = t;
                while y >= crate::world::terrain_gen::y_cur().0 {
                    let h = w.block_at([x, y, z], &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air);
                    let stops = h != sh.air && sh.tables.blocks.get(&h).is_none_or(|b| b.diffuse.is_none_or(|d| d > 0));
                    if stops {
                        top = y;
                        break;
                    }
                    y -= 1;
                }
            }
        } else {
            top = sh.flat.iter().map(|x| x.0).max().unwrap_or(-65);
        }
        self.sky.insert((x, z), top);
        top
    }
}

thread_local! {
    /// 今動かしているモブの段差（variable_max_auto_step。既定 0.6。mod.rs が move_box の前に入れる）
    pub static STEP: std::cell::Cell<f32> = const { std::cell::Cell::new(0.6) };
}

/// 体の箱（足元の中心 pos・幅 w・高さ h）。
pub fn aabb(pos: [f32; 3], w: f32, h: f32) -> [f32; 6] {
    let r = w / 2.0;
    [pos[0] - r, pos[1], pos[2] - r, pos[0] + r, pos[1] + h, pos[2] + r]
}

/// 隣とのつながりで形が変わるブロック。表（dragonfly）の箱は、柵・板ガラス・鉄格子がどのつながりの状態でも柱だけ、
/// 塀は見た目の高さ（0.75〜1）なので、モブの当たりでは腕と高さをここで足す（12/13 Earth: 幅 0.4 の鶏だけが柵の柱の間を抜けていた）
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Conn {
    None,
    /// 柵（木の柵か。木とネザーレンガはつながらない）
    Fence(bool),
    /// 板ガラス・鉄格子
    Thin,
    Gate,
    Wall,
}

thread_local! {
    static CONN: RefCell<std::collections::HashMap<u32, Conn>> = RefCell::new(std::collections::HashMap::new());
}

pub(crate) fn conn_of(sh: &Shared, h: u32) -> Conn {
    if h == sh.air {
        return Conn::None;
    }
    if let Some(c) = CONN.with(|m| m.borrow().get(&h).copied()) {
        return c;
    }
    let has = |k: &str| crate::game::blocks::state::has(&sh.blocks, h, k);
    let c = match sh.blocks.by_hash(h).map(|b| b.name.trim_start_matches("minecraft:")) {
        None => Conn::None,
        Some(n) if n.ends_with("_fence") || n == "fence" => Conn::Fence(n != "nether_brick_fence"),
        Some(n) if n.ends_with("fence_gate") => Conn::Gate,
        Some(_) if has("wall_post_bit") => Conn::Wall,
        Some(n) if has("minecraft:connection_north") && !matches!(n, "fire" | "soul_fire" | "chorus_plant") => Conn::Thin,
        Some(_) => Conn::None,
    };
    CONN.with(|m| m.borrow_mut().insert(h, c));
    c
}

/// 柵・板ガラス・鉄格子の腕（0〜1 の座標）。つながるかは隣のブロックで決める（blocks/place.rs の derive と同じ決まり。
/// 保存された connection_* の状態は古いことがあるので使わない）。柵は柱と同じ幅 0.25・高さ 1.5、板ガラスは幅 0.125・高さ 1
pub(crate) fn arms(t: &mut Terrain, sh: &Shared, p: [i32; 3], conn: Conn) -> Vec<[f32; 6]> {
    let (lo, hi, top) = match conn {
        Conn::Fence(_) => (0.375, 0.625, 1.5),
        Conn::Thin => (0.4375, 0.5625, 1.0),
        _ => return vec![],
    };
    let mut v = vec![];
    // (dx, dz, 隣の向かい合う面: 0 下 1 上 2 北 3 南 4 西 5 東, 腕の箱)
    for (dx, dz, face, arm) in [
        (0, -1, 3usize, [lo, 0.0, 0.0, hi, top, lo]),
        (1, 0, 4, [hi, 0.0, lo, 1.0, top, hi]),
        (0, 1, 2, [lo, 0.0, hi, hi, top, 1.0]),
        (-1, 0, 5, [0.0, 0.0, lo, lo, top, hi]),
    ] {
        let nh = t.block(sh, [p[0] + dx, p[1], p[2] + dz]);
        let nc = conn_of(sh, nh);
        let solid = nh != sh.air && sh.tables.blocks.get(&nh).is_some_and(|b| b.solid[face]);
        let on = match conn {
            Conn::Fence(wooden) => matches!(nc, Conn::Fence(w) if w == wooden) || nc == Conn::Gate || solid,
            _ => matches!(nc, Conn::Thin | Conn::Wall) || solid,
        };
        if on {
            v.push(arm);
        }
    }
    v
}

/// 体の箱のまわりのブロックの箱を集める（世界の座標）。
fn collect(t: &mut Terrain, sh: &Shared, b: [f32; 6], d: [f32; 3], out: &mut Vec<[f32; 6]>) {
    out.clear();
    let lo = [b[0].min(b[0] + d[0]) - 0.01, b[1].min(b[1] + d[1]) - STEP.with(|c| c.get()).max(0.6), b[2].min(b[2] + d[2]) - 0.01];
    let hi = [b[3].max(b[3] + d[0]) + 0.01, b[4].max(b[4] + d[1]) + 0.01, b[5].max(b[5] + d[2]) + 0.01];
    for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
        for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
            for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
                let h = t.block(sh, [x, y, z]);
                let conn = conn_of(sh, h);
                for bx in t.boxes(sh, [x, y, z]) {
                    // 塀は当たりが 1.5 の高さ（表の箱は見た目の高さ 0.75〜1）
                    let top = if conn == Conn::Wall { bx[4].max(1.5) } else { bx[4] };
                    out.push([x as f32 + bx[0], y as f32 + bx[1], z as f32 + bx[2], x as f32 + bx[3], y as f32 + top, z as f32 + bx[5]]);
                }
                if matches!(conn, Conn::Fence(_) | Conn::Thin) {
                    for a in arms(t, sh, [x, y, z], conn) {
                        out.push([x as f32 + a[0], y as f32 + a[1], z as f32 + a[2], x as f32 + a[3], y as f32 + a[4], z as f32 + a[5]]);
                    }
                }
            }
        }
    }
    let (dim, me) = CUR.with(|c| c.get());
    if dim != i32::MIN {
        SOLIDS.with(|s| {
            for (d, r, o) in s.borrow().iter() {
                if *d == dim && *r != me && o[0] < hi[0] && o[3] > lo[0] && o[1] < hi[1] && o[4] > lo[1] && o[2] < hi[2] && o[5] > lo[2] {
                    // 重なっている相手は箱に入れない（中から抜け出せなくなる）
                    if !(o[0] < b[3] && o[3] > b[0] && o[1] < b[4] && o[4] > b[1] && o[2] < b[5] && o[5] > b[2]) {
                        out.push(*o);
                    }
                }
            }
        });
    }
}

/// 1 つの軸で、ぶつかるまでの移動量に縮める。
fn clip(axis: usize, b: &[f32; 6], boxes: &[[f32; 6]], mut d: f32) -> f32 {
    let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
    for o in boxes {
        if b[a1 + 3] <= o[a1] + 1e-4 || b[a1] >= o[a1 + 3] - 1e-4 || b[a2 + 3] <= o[a2] + 1e-4 || b[a2] >= o[a2 + 3] - 1e-4 {
            continue;
        }
        if d > 0.0 && b[axis + 3] <= o[axis] + 1e-4 {
            d = d.min(o[axis] - b[axis + 3]);
        } else if d < 0.0 && b[axis] >= o[axis + 3] - 1e-4 {
            d = d.max(o[axis + 3] - b[axis]);
        }
    }
    d
}

fn shift(b: &mut [f32; 6], axis: usize, d: f32) {
    b[axis] += d;
    b[axis + 3] += d;
}

pub struct Moved {
    pub pos: [f32; 3],
    pub on_ground: bool,
    /// 横にぶつかった
    pub hit_wall: bool,
}

/// 動かす（y → x → z の順に縮める。地面にいて横にぶつかったら段差 0.6 まで登って試す）。
pub fn move_box(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, d: [f32; 3], buf: &mut Vec<[f32; 6]>, was_on_ground: bool) -> Moved {
    let b0 = aabb(pos, w, h);
    collect(t, sh, b0, d, buf);
    let try_move = |start: [f32; 6], d: [f32; 3], buf: &[[f32; 6]]| -> ([f32; 6], [f32; 3]) {
        let mut b = start;
        let dy = clip(1, &b, buf, d[1]);
        shift(&mut b, 1, dy);
        let dx = clip(0, &b, buf, d[0]);
        shift(&mut b, 0, dx);
        let dz = clip(2, &b, buf, d[2]);
        shift(&mut b, 2, dz);
        (b, [dx, dy, dz])
    };
    let (mut b, mut got) = try_move(b0, d, buf);
    let hit_h = (got[0] - d[0]).abs() > 1e-4 || (got[2] - d[2]).abs() > 1e-4;
    if hit_h && was_on_ground {
        // 段差: 0.6（variable_max_auto_step なら STEP）上げてから横、そのあと下ろす
        let up = clip(1, &b0, buf, STEP.with(|c| c.get()));
        let mut s = b0;
        shift(&mut s, 1, up);
        let dx = clip(0, &s, buf, d[0]);
        shift(&mut s, 0, dx);
        let dz = clip(2, &s, buf, d[2]);
        shift(&mut s, 2, dz);
        let down = clip(1, &s, buf, -up + d[1].min(0.0));
        shift(&mut s, 1, down);
        if dx * dx + dz * dz > got[0] * got[0] + got[2] * got[2] + 1e-6 {
            b = s;
            got = [dx, up + down, dz];
        }
    }
    // 下へ動こうとして止められた = 地面の上（段差を登ったときも地面）
    let on_ground = (d[1] < 0.0 && got[1] > d[1] + 1e-5) || (hit_h && was_on_ground && got[1] > 0.0);
    let hit_wall = (got[0] - d[0]).abs() > 1e-4 || (got[2] - d[2]).abs() > 1e-4;
    Moved { pos: [(b[0] + b[3]) / 2.0, b[1], (b[2] + b[5]) / 2.0], on_ground, hit_wall }
}

/// 体が水に入っているか（足元か腰）。
pub fn in_water(t: &mut Terrain, sh: &Shared, pos: [f32; 3], h: f32) -> bool {
    let x = pos[0].floor() as i32;
    let z = pos[2].floor() as i32;
    t.is_water(sh, [x, pos[1].floor() as i32, z]) || t.is_water(sh, [x, (pos[1] + h * 0.5).floor() as i32, z])
}

pub fn in_lava(t: &mut Terrain, sh: &Shared, pos: [f32; 3]) -> bool {
    matches!(t.kind(sh, [pos[0].floor() as i32, pos[1].floor() as i32, pos[2].floor() as i32]), Some(Kind::Lava))
}
