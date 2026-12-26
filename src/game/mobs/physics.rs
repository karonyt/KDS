//! モブの体の動き: ブロックの箱（Tables.blocks の boxes）との当たり判定・重力・摩擦・水の中・段差を登る。
//! 値は Java/Bedrock の歩くモブと同じ（重力 0.08・空気 0.98・地面の摩擦 0.6×0.91・段差 0.6・ジャンプ 0.42）。
//! ブロックは Terrain で 1 tick の間だけ覚える（同じブロックを何度も読まない）。

use crate::game::session::Shared;
use crate::game::survival::Kind;
use crate::world::border;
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
    pub(super) memo: super::memo::Memo,
    /// 1 層目が水でないマスの「中が水か」（昆布・海草・2 層目が水）の覚え。memo と一緒に忘れる
    wet: super::memo::Memo,
    /// 水の流れを見るときのマス（2 層目の水も合わせた fluid_push::merge）の覚え。memo と一緒に忘れる
    fl: super::memo::Memo,
    /// 列ごとの「空をさえぎるいちばん上のブロック」の y（日光・空の光）。ときどき消す
    sky: crate::game::redstone::kind::Map<(i32, i32), i32>,
    pub reads: u64,
    /// どの次元の覚えか（dim::idx。sync が決める）。まだなら今の次元（dim::current）を読む
    slot: Option<usize>,
    /// ワールドの変化をどこまで見たか（None なら次の sync で全部忘れる）
    seen: Option<u64>,
    buf: Vec<[i32; 3]>,
    /// 直前の sync で変わったブロックの列（x, z）
    cols: std::collections::HashSet<(i32, i32)>,
}

const FULL: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
/// 雪の層（height 0〜7）の、モブの当たり
static SNOW: [[[f32; 6]; 1]; 8] = {
    let mut a = [[[0.0, 0.0, 0.0, 1.0, 0.0, 1.0]]; 8];
    let mut i = 0;
    while i < 8 {
        a[i][0][4] = i as f32 * 0.125;
        i += 1;
    }
    a
};

impl Terrain {
    pub fn clear(&mut self) {
        self.memo.clear();
        self.wet.clear();
        self.fl.clear();
        self.seen = None;
    }

    /// この覚えの次元のワールド。今の次元（dim::current）で読むと、dim::enter を忘れた所から別の次元の同じ座標のブロックが覚えに入り、変わるまで残る。
    /// 12/25 #1560: mobfight.rs の相手探しが、ネザーの覚えに地上のブロックを入れていて、スケルトンが壁ごしにゴーレムを狙って撃ち続けた
    fn world<'a>(&self, sh: &'a Shared) -> Option<&'a crate::world::source::KwfWorld> {
        match self.slot {
            Some(i) => sh.worlds.get(i),
            None => sh.world(),
        }
    }

    /// 1 tick の始め: 前の tick から変わったブロックだけ忘れる（w はこの覚えの次元のワールド）
    pub fn sync(&mut self, w: Option<&crate::world::source::KwfWorld>) {
        let Some(w) = w else { return };
        self.slot = Some(crate::game::dim::idx(w.dim));
        // 膨らみすぎたら全部忘れる（遠くへ行ったモブの跡など）
        if self.memo.full() {
            self.clear();
        }
        match self.seen {
            Some(seq) => {
                self.buf.clear();
                self.cols.clear();
                match w.edits_since(seq, &mut self.buf) {
                    Some(n) => {
                        for p in self.buf.iter() {
                            self.cols.insert((p[0], p[2]));
                            self.memo.remove(p);
                            self.wet.remove(p);
                            self.fl.remove(p);
                            self.sky.remove(&(p[0], p[2]));
                        }
                        self.seen = Some(n);
                    }
                    None => {
                        self.memo.clear();
                        self.wet.clear();
                        self.fl.clear();
                        self.sky.clear();
                        self.buf.clear();
                        self.seen = Some(w.edit_seq());
                    }
                }
            }
            None => {
                self.memo.clear();
                self.wet.clear();
                self.fl.clear();
                self.buf.clear();
                self.seen = Some(w.edit_seq());
            }
        }
    }
    /// 直前の sync で分かった、前の tick から変わったブロック（全部忘れたときは空）
    pub fn edited(&self) -> &[[i32; 3]] {
        &self.buf
    }
    /// 体のいる列のブロックが、前の tick から変わったか。止まって眠っているモブも、置かれたブロックからすぐ出す
    /// （BDS 1.26.70.3 は次の tick。前は遠いモブだと 4 秒ほど埋まったままのことがあった 12/23）
    pub fn stirred(&self, pos: [f32; 3], w: f32) -> bool {
        if self.cols.is_empty() {
            return false;
        }
        let r = w / 2.0;
        ((pos[0] - r).floor() as i32..=(pos[0] + r).floor() as i32).any(|x| ((pos[2] - r).floor() as i32..=(pos[2] + r).floor() as i32).any(|z| self.cols.contains(&(x, z))))
    }
    pub fn clear_sky(&mut self) {
        self.sky.clear();
    }
    pub fn block(&mut self, sh: &Shared, p: [i32; 3]) -> u32 {
        if let Some(h) = self.memo.get(p) {
            return h;
        }
        self.reads += 1;
        let h = match self.world(sh) {
            Some(w) => w.block_at(p, &sh.blocks, sh.air, sh.fallback_block).unwrap_or(sh.air),
            // 平らな地面（KARO_WORLD なし）
            None => sh.flat.iter().find(|(y, _)| *y == p[1]).map(|x| x.1).unwrap_or(sh.air),
        };
        self.memo.insert(p, h);
        h
    }
    /// 水の流れを見るときのマス: 1 層目が水ならそれ、でなければ 2 層目の水（水を含んだブロック・泡の柱の中の水。fluid_push::merge）。
    /// 落ちている物（entities.rs）・経験値（xp.rs）と同じ見方。モブは前は 1 層目だけ見ていて、泡の柱・水を含んだリピーターの水が
    /// 流れに入らず、泡の柱の中のゾンビピグリンが、隣の 1 段低い水（水を含んだリピーター）の方へ押されなかった
    /// （BDS 1.26.70.3: 資源2 の処理層で、柱の中のモブはトラップドアの側 z -3222.3 へ寄る。12/18 #1566）
    pub fn fluid(&mut self, sh: &Shared, p: [i32; 3]) -> u32 {
        let h = self.block(sh, p);
        if h == sh.air || matches!(sh.body.kinds.get(&h), Some(Kind::Water(_))) {
            return h;
        }
        if let Some(v) = self.fl.get(p) {
            return v;
        }
        let v = match self.world(sh).and_then(|w| w.layers_at(p, &sh.blocks, sh.air, sh.fallback_block)) {
            Some(l) => crate::game::fluid_push::merge(sh, l),
            None => h,
        };
        self.fl.insert(p, v);
        v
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
    /// 投げた物・矢・見通し・爆発の陰が当たる箱（items.rs の clip。柵・板ガラス・鉄格子が隣とつながる腕も。腕の高さは 1）
    pub fn clip<'a>(&mut self, sh: &'a Shared, p: [i32; 3]) -> std::borrow::Cow<'a, [[f32; 6]]> {
        let h = self.block(sh, p);
        if !matches!(conn_of(sh, h), Conn::Fence(_) | Conn::Thin) {
            return sh.tables.clip_boxes(h, sh.air).into();
        }
        clip_with(sh, &mut |q| self.block(sh, q), p, h).into()
    }
    /// モブ・乗り物・TNT・落ちるブロックが立つ・ぶつかる箱。雪の層だけ boxes（落ちた物・矢）より 1 段低く、height×0.125
    /// （1 枚は当たりなし。BDS 1.26.70.3 12/23・bp/KaroSmD: 牛・ニワトリ・ゾンビ・防具立て・TNT・ボート・トロッコが 0・0.125…0.875）
    pub fn walk_boxes<'a>(&mut self, sh: &'a Shared, p: [i32; 3]) -> &'a [[f32; 6]] {
        let h = self.block(sh, p);
        if h == sh.air {
            return &[];
        }
        match sh.tables.blocks.get(&h) {
            Some(b) => match b.snow {
                Some(0) => &[],
                Some(n) => &SNOW[n as usize & 7],
                None => &b.boxes,
            },
            None => &FULL,
        }
    }
    pub fn kind(&mut self, sh: &Shared, p: [i32; 3]) -> Option<Kind> {
        let h = self.block(sh, p);
        if h == sh.air {
            return None;
        }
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
        if let Some(v) = self.wet.get(p) {
            return v != 0;
        }
        let v = sh.blocks.by_hash(h).is_some_and(|b| matches!(b.name.as_str(), "minecraft:kelp" | "minecraft:seagrass"))
            || self.world(sh).and_then(|w| w.layers_at(p, &sh.blocks, sh.air, sh.fallback_block)).is_some_and(|(_, l1)| matches!(sh.body.kinds.get(&l1), Some(Kind::Water(_))));
        self.wet.insert(p, v as u32);
        v
    }
    /// 体が通れる（箱が無く、溶岩・火でない）。箱はモブの体の箱（walk_boxes）で見る。
    /// 雪の層 1 枚は体には当たらない（落ちた物・矢には 0.125 の箱がある）。前は boxes で見ていて、雪が 1 枚積もった地面を
    /// 道探しが「通れない」とし、その上のモブが 1 歩も動かなかった（12/24・KaroSnw1: 900 tick で牛・ゾンビ・村人とも 0 歩。BDS 1.26.70.3 は歩く）
    pub fn passable(&mut self, sh: &Shared, p: [i32; 3]) -> bool {
        self.walk_boxes(sh, p).is_empty() && !matches!(self.kind(sh, p), Some(Kind::Lava | Kind::Fire(_) | Kind::Campfire(_) | Kind::Cactus | Kind::SweetBerry(_)))
    }
    /// 上に立てる（箱の上面が 0.5 より上で、危なくない）。
    /// 足場の上は道にしない（Java の道探しは CollisionContext.empty で足場の当たりが空＝OPEN になり、上に立つ点にならない）。
    /// 前は上の板（上面 1.0）を 1 マスの段差として道にし、跳んで乗って足場づたいに歩いた（12/20 #1610 資源1: ガラスで囲った村人が
    /// 足場を登って逃げた・#1388）
    pub fn standable(&mut self, sh: &Shared, p: [i32; 3]) -> bool {
        let bxs = self.walk_boxes(sh, p);
        if is_scaffold_box(bxs) && is_scaffold(sh, self.block(sh, p)) {
            return false;
        }
        let top = bxs.iter().map(|b| b[4]).fold(0.0f32, f32::max);
        top >= 0.5 && !matches!(self.kind(sh, p), Some(Kind::Magma | Kind::Cactus | Kind::Campfire(_)))
    }
    /// 空をさえぎる、いちばん上のブロックの y（無ければ -65）。光の通るブロック（diffuse が 0）は数えない。
    pub fn sky_top(&mut self, sh: &Shared, x: i32, z: i32) -> i32 {
        if let Some(&y) = self.sky.get(&(x, z)) {
            return y;
        }
        let mut top = -65;
        if let Some(w) = self.world(sh) {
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
    /// 今動かしている体の箱（mod.rs の body_box）に入っていない、本当の幅の残り（片側。ボートは幅 1.4 を 1.0 で動かすので 0.2）。ボーダーの柱だけは本当の
    /// 幅で当たる（BDS 1.26.70.3: 空のボートは柱の 0.7 手前で止まる）
    pub static WIDE: Cell<f32> = const { Cell::new(0.0) };
    /// 今動かしているモブの段差（variable_max_auto_step。既定 0.6。mod.rs が move_box の前に入れる）
    pub static STEP: std::cell::Cell<f32> = const { std::cell::Cell::new(0.6) };
    /// 今動かしているモブが、ここまでに落ちた高さ。2.5 を超えると、粉雪が高さ 0.9 の床になる（BDS 1.26.70.3 12/24 bp/KaroSt1。
    /// 着いて 0 に戻ってから沈む。Java の PowderSnowBlock の FALLING_COLLISION_SHAPE と同じ）
    pub static DROP: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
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
    /// 柵のゲート（北か南を向いているか）。柵は、ゲートと横に並んだ側だけつながる（blocks/place.rs の derive と同じ）
    Gate(bool),
    Wall,
    /// 階段（高い側 0 東・1 西・2 南・3 北。逆さか）
    Stair(u8, bool),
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
        Some(n) if n.ends_with("fence_gate") => Conn::Gate(matches!(crate::game::blocks::state::get_s(&sh.blocks, h, "minecraft:cardinal_direction"), Some("north" | "south") | None)),
        Some(_) if has("wall_post_bit") => Conn::Wall,
        Some(n) if has("minecraft:connection_north") && !matches!(n, "fire" | "soul_fire" | "chorus_plant" | "trip_wire") => Conn::Thin,
        Some(n) if n.ends_with("_stairs") => {
            let i = |k: &str| crate::game::blocks::state::get_i(&sh.blocks, h, k).unwrap_or(0);
            Conn::Stair(i("weirdo_direction") as u8 & 3, i("upside_down_bit") == 1)
        }
        Some(_) => Conn::None,
    };
    CONN.with(|m| m.borrow_mut().insert(h, c));
    c
}

/// 柵・板ガラス・鉄格子の腕（0〜1 の座標）。つながるかは隣のブロックで決める（blocks/place.rs の derive と同じ決まり。
/// 保存された connection_* の状態は古いことがあるので使わない）。柵は柱と同じ幅 0.25・高さ 1.5、板ガラスは幅 0.125・高さ 1
pub(crate) fn arms(t: &mut Terrain, sh: &Shared, p: [i32; 3], conn: Conn) -> Vec<[f32; 6]> {
    arms_with(sh, &mut |q| t.block(sh, q), p, conn)
}

/// 同じ。マスのブロックを get で引く（Terrain を持たない所: 落ちた物・経験値・人）
pub(crate) fn arms_with(sh: &Shared, get: &mut dyn FnMut([i32; 3]) -> u32, p: [i32; 3], conn: Conn) -> Vec<[f32; 6]> {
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
        let nh = get([p[0] + dx, p[1], p[2] + dz]);
        let nc = conn_of(sh, nh);
        let solid = nh != sh.air && sh.tables.blocks.get(&nh).is_some_and(|b| b.solid[face]);
        let on = match conn {
            Conn::Fence(wooden) => matches!(nc, Conn::Fence(w) if w == wooden) || nc == Conn::Gate(dx != 0) || solid,
            _ => matches!(nc, Conn::Thin | Conn::Wall) || solid,
        };
        if on {
            v.push(arm);
        }
    }
    v
}

/// 階段の体の当たり（板 1 枚と高い側）。隣の階段と直角に並ぶと角になる: 高い側の隣が直角なら高い所は重なる 1/4 だけ（外の角）、
/// 低い側の隣が直角なら、その階段の高い側の 1/4 も高い（内の角）。角を作る先の隣に自分と同じ向きの階段があれば、まっすぐのまま。
/// Java の StairBlock.getStairsShape と同じ決まりで、BDS 1.26.70.3 の落とし物・ニワトリの止まる高さもこのとおり（12/24 bp/KaroSt1）。
/// BDS は保存された minecraft:corner を見ない（1 つだけ置いた inner_left・outer_right などは、どれもまっすぐ。bp/KaroSh1）。
/// 矢・投げた物は角でもまっすぐの形のまま（表の箱。items.rs）
fn stair_shape(sh: &Shared, get: &mut dyn FnMut([i32; 3]) -> u32, p: [i32; 3], dir: u8, top: bool) -> Vec<[f32; 6]> {
    // 0 東・1 西・2 南・3 北（反対側は ^1）
    let mut at = |d: u8| {
        let (dx, dz) = [(1, 0), (-1, 0), (0, 1), (0, -1)][d as usize & 3];
        conn_of(sh, get([p[0] + dx, p[1], p[2] + dz]))
    };
    let turned = |c: Conn| match c {
        Conn::Stair(f, t) if t == top && f >> 1 != dir >> 1 => Some(f),
        _ => None,
    };
    let me = Conn::Stair(dir, top);
    let mut outer = turned(at(dir));
    if outer.is_some_and(|f| at(f ^ 1) == me) {
        outer = None;
    }
    let mut inner = if outer.is_none() { turned(at(dir ^ 1)) } else { None };
    if inner.is_some_and(|f| at(f) == me) {
        inner = None;
    }
    let (slab, high) = if top { ((0.5, 1.0), (0.0, 0.5)) } else { ((0.0, 0.5), (0.5, 1.0)) };
    let cut = |b: &mut [f32; 6], d: u8| match d {
        0 => b[0] = 0.5,
        1 => b[3] = 0.5,
        2 => b[2] = 0.5,
        _ => b[5] = 0.5,
    };
    let mut hi = [0.0, high.0, 0.0, 1.0, high.1, 1.0];
    let mut quarter = hi;
    cut(&mut hi, dir);
    if let Some(f) = outer {
        cut(&mut hi, f);
    }
    let mut v = vec![[0.0, slab.0, 0.0, 1.0, slab.1, 1.0], hi];
    if let Some(f) = inner {
        cut(&mut quarter, dir ^ 1);
        cut(&mut quarter, f);
        v.push(quarter);
    }
    v
}

/// マス p（ブロック h）の当たりの箱（0〜1 の座標）。表の箱に、柵・板ガラス・鉄格子が隣とつながる腕を足した物（階段は角の形）。
/// 表だけを見ると、柱と柱の間（柵は 0.75 マス・板ガラスは 0.875 マス）が空いていて、点や小さい体が通り抜ける
pub(crate) fn shape_with(sh: &Shared, get: &mut dyn FnMut([i32; 3]) -> u32, p: [i32; 3], h: u32) -> Vec<[f32; 6]> {
    let conn = conn_of(sh, h);
    if let Conn::Stair(dir, top) = conn {
        return stair_shape(sh, get, p, dir, top);
    }
    let mut v = sh.tables.boxes(h, sh.air);
    if matches!(conn, Conn::Fence(_) | Conn::Thin) {
        v.extend(arms_with(sh, get, p, conn));
    }
    v
}

/// Terrain::clip と同じ箱を、マスのブロックを get で引いて出す（Terrain を持たない所: ピストンに押された矢）。
/// 柵・板ガラス・鉄格子は、柱とつながった腕を全部囲む 1 つの箱（塀と同じ。直角につながる角では、腕の無い隅も当たりになる。
/// BDS 1.26.70.3 12/24・bp/KaroFn2 の真上からの矢。まっすぐつながった物・1 本だけの物は腕と同じ形）
pub(crate) fn clip_with(sh: &Shared, get: &mut dyn FnMut([i32; 3]) -> u32, p: [i32; 3], h: u32) -> Vec<[f32; 6]> {
    let mut v = sh.tables.clip_boxes(h, sh.air).to_vec();
    let conn = conn_of(sh, h);
    if matches!(conn, Conn::Fence(_) | Conn::Thin) {
        let arms = arms_with(sh, get, p, conn);
        if let Some(b) = v.first_mut() {
            for a in arms {
                for i in 0..3 {
                    b[i] = b[i].min(a[i]);
                    b[i + 3] = b[i + 3].max(a[i + 3]);
                }
            }
            b[4] = b[4].min(1.0);
        }
    }
    v
}

/// a から c まで、ブロックの箱（投げた物が当たる形: Terrain::clip）に当たらずに見通せるか。通るマスを順にたどって、箱と線分を比べる。
/// skip のマスは見ない。モブが相手を見る線（目から目）・爆発の陰・スポナーから人への線で使う。
/// BDS 1.26.70.3 12/24（bp/KaroSe3: スケルトンが撃つか・ゾンビが寄るかを 27 通りの遮る物で）: 石・ガラス・板ガラス・鉄格子・柵・塀・
/// 閉じたゲート・葉・氷・スライム・チェスト・鎖・上ハーフ・階段・閉じたドア・開いたトラップドアは見えない。クモの巣・足場・目より低い
/// 石やハーフ・横を通り抜けられるドアは見える。前は「横の幅が 0.5 より大きい箱」だけを 0.5 刻みで見ていて、板ガラス・柵・塀・ゲート越しに
/// 狙い、ドアは向きを逆に見ていた
pub(super) fn clear_line(t: &mut Terrain, sh: &Shared, a: [f32; 3], c: [f32; 3], skip: &[[i32; 3]]) -> bool {
    let d = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let mut cell = [a[0].floor() as i32, a[1].floor() as i32, a[2].floor() as i32];
    let end = [c[0].floor() as i32, c[1].floor() as i32, c[2].floor() as i32];
    let step = [d[0].signum() as i32, d[1].signum() as i32, d[2].signum() as i32];
    // 次のマスの境目までの割合
    let mut next = [f32::MAX; 3];
    let mut per = [f32::MAX; 3];
    for i in 0..3 {
        if d[i].abs() > 1e-9 {
            let edge = if d[i] > 0.0 { cell[i] as f32 + 1.0 } else { cell[i] as f32 };
            next[i] = (edge - a[i]) / d[i];
            per[i] = 1.0 / d[i].abs();
        }
    }
    for _ in 0..256 {
        let clip = if skip.contains(&cell) { std::borrow::Cow::Borrowed(&[][..]) } else { t.clip(sh, cell) };
        for bx in clip.iter() {
            // 線分と箱（スラブ法）。触れるだけは当たりにしない
            let (mut t0, mut t1) = (0.0f32, 1.0f32);
            let mut miss = false;
            for i in 0..3 {
                let (lo, hi) = (cell[i] as f32 + bx[i], cell[i] as f32 + bx[i + 3]);
                if d[i].abs() < 1e-9 {
                    if a[i] <= lo || a[i] >= hi {
                        miss = true;
                        break;
                    }
                } else {
                    let (u, v) = ((lo - a[i]) / d[i], (hi - a[i]) / d[i]);
                    t0 = t0.max(u.min(v));
                    t1 = t1.min(u.max(v));
                }
            }
            // 閉じたゲートの、マスより上から入る線は当たらない（thrown::over と同じ）
            if !miss && t1 - t0 > 1e-5 && !(bx[4] > 1.0 && a[1] + d[1] * t0 > cell[1] as f32 + 1.0) {
                return false;
            }
        }
        if cell == end {
            break;
        }
        let i = if next[0] <= next[1] && next[0] <= next[2] { 0 } else if next[1] <= next[2] { 1 } else { 2 };
        if next[i] > 1.0 {
            break;
        }
        cell[i] += step[i];
        next[i] += per[i];
    }
    true
}

/// モブが相手を見る線（目から目へ）: ブロックに遮られず、ボーダーの柱も横切らない。
/// BDS 1.26.70.3 12/25（bp/KaroBord1）: ボーダーのブロックが足もと・14 マス上・6 マス下のどこにあっても、ゾンビとクモは柱の向こうの人を
/// 狙わなかった（無ければ寄ってくる）。minecraft.wiki「Border」: cannot target a player or other mob through them
pub(super) fn sees(t: &mut Terrain, sh: &Shared, a: [f32; 3], c: [f32; 3]) -> bool {
    !border_cuts(sh, t.world(sh), a, c) && clear_line(t, sh, a, c, &[])
}

/// a と c の間にボーダーの柱があるか。柱越しには殴れない（BDS 1.26.70.3 12/25 bp/KaroBordM: 柱に着いて止まった、怒ったゾンビ・オオカミ・
/// 鉄のゴーレムは、1.3〜1.7 先の人を 1 度も傷つけなかった。柱が無ければ 2〜5 回）
pub(super) fn border_between(sh: &Shared, a: [f32; 3], c: [f32; 3]) -> bool {
    border_cuts(sh, sh.world(), a, c)
}

fn border_cuts(sh: &Shared, w: Option<&crate::world::source::KwfWorld>, a: [f32; 3], c: [f32; 3]) -> bool {
    border::any() && w.is_some_and(|w| crosses_border([a[0], a[2]], [c[0], c[2]], |cx, cz| w.border_cols(cx, cz, &sh.blocks, sh.fallback_block)))
}

/// マス lo〜hi（x, z）に、ボーダーの柱が 1 本でもあるか
pub(super) fn border_in(sh: &Shared, lo: [i32; 2], hi: [i32; 2]) -> bool {
    if !border::any() {
        return false;
    }
    let Some(w) = sh.world() else { return false };
    let mut v = vec![];
    border_walls(&[0.0; 6], lo.map(|v| v as f32), hi.map(|v| v as f32), 0.0, |cx, cz| w.border_cols(cx, cz, &sh.blocks, sh.fallback_block), &mut v);
    !v.is_empty()
}

/// チャンクの柱の表（z ごとの x のビット）で、マス (x, z) がボーダーか
fn has_col(c: &border::Cols, x: i32, z: i32) -> bool {
    c[(z & 15) as usize] >> (x & 15) & 1 != 0
}

/// 上から見た線分 a → c（x, z）が、ボーダーの柱のマスを通るか。cols はチャンクの柱（KwfWorld::border_cols）
fn crosses_border(a: [f32; 2], c: [f32; 2], mut cols: impl FnMut(i32, i32) -> Option<border::Cols>) -> bool {
    let d = [c[0] - a[0], c[1] - a[1]];
    let mut cell = [a[0].floor() as i32, a[1].floor() as i32];
    let end = [c[0].floor() as i32, c[1].floor() as i32];
    let (mut next, mut per) = ([f32::MAX; 2], [f32::MAX; 2]);
    for i in 0..2 {
        if d[i].abs() > 1e-9 {
            next[i] = (if d[i] > 0.0 { cell[i] as f32 + 1.0 } else { cell[i] as f32 } - a[i]) / d[i];
            per[i] = 1.0 / d[i].abs();
        }
    }
    let mut near = ((i32::MIN, 0), None);
    for _ in 0..256 {
        let k = (cell[0] >> 4, cell[1] >> 4);
        if near.0 != k {
            near = (k, cols(k.0, k.1));
        }
        if near.1.as_ref().is_some_and(|b| has_col(b, cell[0], cell[1])) {
            return true;
        }
        let i = if next[0] <= next[1] { 0 } else { 1 };
        if cell == end || next[i] > 1.0 {
            break;
        }
        cell[i] += d[i].signum() as i32;
        next[i] += per[i];
    }
    false
}

/// ボーダーの柱の壁（world/border.rs）: lo〜hi（x・z）に掛かる柱を、上下に果てのない箱にして out へ足す。
/// BDS 1.26.70.3 12/25（bp/KaroBord1。柱の向こうへ勢いをつけた）: ブロックの高さに関係なく、落とした物は −.125・ゾンビ −.3・豚 −.45・
/// TNT −.49・ボート −.7（どれも体の箱がちょうど触れる所）で止まる。矢と雪玉は通る（thrown.rs はここを使わない）。
/// 高さは ±∞ のまま渡す: clip の上下の軸では「埋まっている箱」の真ん中が数にならず、どちらへも縮めない（壁に触れたまま落ちる・跳べる）。
/// wide は、体 b の箱に入っていない幅（片側。WIDE）。体の代わりに柱を横へ広げる。広げるともう重なる柱はそのまま
fn border_walls(b: &Aabb, lo: [f32; 2], hi: [f32; 2], wide: f32, mut cols: impl FnMut(i32, i32) -> Option<border::Cols>, out: &mut Vec<Aabb>) {
    let f = |v: f32| v.floor() as i32;
    let ((x0, x1), (z0, z1)) = ((f(lo[0] - wide), f(hi[0] + wide)), (f(lo[1] - wide), f(hi[1] + wide)));
    for cz in z0 >> 4..=z1 >> 4 {
        for cx in x0 >> 4..=x1 >> 4 {
            let Some(c) = cols(cx, cz) else { continue };
            for z in z0.max(cz << 4)..=z1.min((cz << 4) + 15) {
                for x in x0.max(cx << 4)..=x1.min((cx << 4) + 15) {
                    if !has_col(&c, x, z) {
                        continue;
                    }
                    let wall = |by: f32| [x as f32 - by, f32::NEG_INFINITY, z as f32 - by, x as f32 + 1.0 + by, f32::INFINITY, z as f32 + 1.0 + by];
                    let far = wall(wide);
                    out.push(if wide > 0.0 && inside(b, &far, slack(b)) { wall(0.0) } else { far });
                }
            }
        }
    }
}

/// Terrain を使わずに動く物（落ちている物・経験値の玉）の横の動き d（x, z）を、ボーダーの柱の手前までに縮める。
/// pos は体の真ん中（x, z）、half は幅の半分
pub(crate) fn border_stop(sh: &Shared, pos: [f32; 2], half: f32, d: [f32; 2]) -> [f32; 2] {
    // 1 tick に 100 を超える動きは見ない（調べるチャンクが増えすぎる）
    if !border::any() || d == [0.0; 2] || !d.iter().all(|v| v.abs() <= 100.0) {
        return d;
    }
    let Some(w) = sh.world() else { return d };
    stop_at_walls(pos, half, d, |cx, cz| w.border_cols(cx, cz, &sh.blocks, sh.fallback_block))
}

fn stop_at_walls(pos: [f32; 2], half: f32, d: [f32; 2], cols: impl FnMut(i32, i32) -> Option<border::Cols>) -> [f32; 2] {
    let mut walls = vec![];
    let mut b = [pos[0] - half, 0.0, pos[1] - half, pos[0] + half, 1.0, pos[1] + half];
    let (lo, hi) = ([0, 1].map(|i| pos[i] - half + d[i].min(0.0) - 0.01), [0, 1].map(|i| pos[i] + half + d[i].max(0.0) + 0.01));
    border_walls(&b, lo, hi, 0.0, cols, &mut walls);
    if walls.is_empty() {
        return d;
    }
    let dx = clip(0, &b, &walls, d[0]);
    shift(&mut b, 0, dx);
    [dx, clip(2, &b, &walls, d[1])]
}

/// 体の箱のまわりのブロックの箱を集める（世界の座標）。up = 段差を登って試すとき、体が上がる高さ（その分だけ上のマスも見る）
fn collect(t: &mut Terrain, sh: &Shared, b: [f32; 6], d: [f32; 3], up: f32, out: &mut Vec<[f32; 6]>) {
    out.clear();
    let snow_floor = DROP.with(|c| c.get()) > 2.5;
    let lo = [b[0].min(b[0] + d[0]) - 0.01, b[1].min(b[1] + d[1]) - STEP.with(|c| c.get()).max(0.6), b[2].min(b[2] + d[2]) - 0.01];
    let hi = [b[3].max(b[3] + d[0]) + 0.01, b[4].max(b[4] + d[1]).max(b[4] + up) + 0.01, b[5].max(b[5] + d[2]) + 0.01];
    for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
        for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
            for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
                let h = t.block(sh, [x, y, z]);
                // 空気には箱が無い（体のまわりのほとんど。大きなモブは 1 回に 200 マスほど見る）
                if h == sh.air {
                    continue;
                }
                let conn = conn_of(sh, h);
                // 足場の上の板は、体の下の面がその上（板の上面より上）にあるときだけ当たる（下・中・横からは素通り）
                let bxs = t.walk_boxes(sh, [x, y, z]);
                if is_scaffold_box(bxs) && is_scaffold(sh, h) && !scaffold_collides(b[1], y) {
                    continue;
                }
                let corner;
                let bxs = if let Conn::Stair(dir, top) = conn {
                    corner = stair_shape(sh, &mut |q| t.block(sh, q), [x, y, z], dir, top);
                    &corner[..]
                } else {
                    bxs
                };
                for bx in bxs {
                    out.push([x as f32 + bx[0], y as f32 + bx[1], z as f32 + bx[2], x as f32 + bx[3], y as f32 + bx[4], z as f32 + bx[5]]);
                }
                if snow_floor && h != sh.air && sh.blocks.by_hash(h).is_some_and(|b| b.name == "minecraft:powder_snow") {
                    out.push([x as f32, y as f32, z as f32, x as f32 + 1.0, y as f32 + 0.9, z as f32 + 1.0]);
                }
                if matches!(conn, Conn::Fence(_) | Conn::Thin) {
                    for a in arms(t, sh, [x, y, z], conn) {
                        out.push([x as f32 + a[0], y as f32 + a[1], z as f32 + a[2], x as f32 + a[3], y as f32 + a[4], z as f32 + a[5]]);
                    }
                }
            }
        }
    }
    // 奈落の床（見えない岩盤）: 上から来た体だけを止める。床より下へ置かれた体は止めない（mod.rs が −128 で消す）。
    // BDS 1.26.70.3 で牛・アイアンゴーレムは足もとが下限の 40 マス下（地上 −104・ネザーとエンド −40）で止まった。minecraft.wiki「Void」:
    // At Y=-105 / Y=-41, there is a void floor made of invisible bedrock, preventing entities from falling further
    let floor = crate::world::terrain_gen::void_floor(crate::game::dim::current());
    if lo[1] < floor && b[1] >= floor - 1e-3 {
        out.push([lo[0] - 1.0, floor - 1.0, lo[2] - 1.0, hi[0] + 1.0, floor, hi[2] + 1.0]);
    }
    if border::any() {
        if let Some(w) = sh.world() {
            let wide = WIDE.with(|c| c.get());
            border_walls(&b, [lo[0], lo[2]], [hi[0], hi[2]], wide, |cx, cz| w.border_cols(cx, cz, &sh.blocks, sh.fallback_block), out);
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

/// 足場の当たりの形（上の板 1 枚。items.rs で BDS の実測に合わせた形）か。名前を引く前の安い絞り込み
fn is_scaffold_box(b: &[[f32; 6]]) -> bool {
    b.len() == 1 && b[0] == [0.0, 0.875, 0.0, 1.0, 1.0, 1.0]
}

/// 足場（scaffolding）か
pub(crate) fn is_scaffold(sh: &Shared, h: u32) -> bool {
    sh.blocks.by_hash(h).is_some_and(|b| b.name == "minecraft:scaffolding")
}

/// ピストンで動いている途中のブロック（moving_block）か
pub(crate) fn is_moving(sh: &Shared, h: u32) -> bool {
    static H: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    H.get_or_init(|| crate::game::blocks::state::of(&sh.blocks, "minecraft:moving_block", &[]).into_iter().collect()).contains(&h)
}

/// 足場（y のマス）の上の板が、体の下の面 bottom の体に当たるか。
/// Java ScaffoldingBlock.getCollisionShape: context.isAbove(Shapes.block(), pos, true)（体の足が y+1 − 1e-5 より上）のときだけ
/// 上の板（STABLE_SHAPE）、それ以外は空（下から・中・横からは通り抜ける）。minecraft.wiki「Scaffolding」: 中ではプレイヤーもモブも遅くなる
/// （中に入れる）。BDS 1.26.70.3 でも上から落とした石は 1.0 で止まる（12/17 items.rs）。
/// しゃがんで降りる（isDescending）のはプレイヤーだけでモブには無い
pub(crate) fn scaffold_collides(bottom: f32, y: i32) -> bool {
    bottom > (y + 1) as f32 - 1e-3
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
        } else {
            // もう埋まっている箱: 外へは動けるが、中へ（箱の真ん中の側へ）は動けない（minecraft.wiki「Entity」。前は埋まった箱を見ず、
            // 壁に少し埋まった大きいモブがそのまま壁の中・向こう側へ歩けた。#1578 12/20 ゲートで敵が壁を貫通）
            let (bc, oc) = ((b[axis] + b[axis + 3]) / 2.0, (o[axis] + o[axis + 3]) / 2.0);
            if d > 0.0 && bc < oc {
                d = 0.0;
            } else if d < 0.0 && bc > oc {
                d = 0.0;
            }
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
    // 段差で上がったあとの頭のマスも集める。前は今の体の上の端までしか見ず、段（下ハーフ）の真上が石でも、頭を石に入れたまま登った
    // （高さ 0.98 の子供のゾンビピグリンが 0.5 のすき間へ入って窒息した。12/23 #1610）
    let step = if was_on_ground && (d[0] != 0.0 || d[2] != 0.0) { STEP.with(|c| c.get()) } else { 0.0 };
    collect(t, sh, b0, d, step, buf);
    slide(b0, d, buf, was_on_ground)
}

/// トロッコを動かす（レールの外）。モブと違うのは 2 つ（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpA1.js。石・ガラス・ソウルサンド・上下のハーフ・
/// 階段・柵・カーペットのどれでも同じ）:
/// - もう埋まっているブロックには当たらない。中から外へも、中の奥へも動く（モブの箱は奥へ動けない: clip）。止めるのは、まだ重なっていない先のブロックだけ
/// - 段差を登らない。カーペット（0.0625）の手前でも止まる
/// 前はモブと同じ動きで、ブロックの真ん中より手前に埋まったトロッコは、押しても動かなかった
pub fn move_cart(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, d: [f32; 3], buf: &mut Vec<[f32; 6]>) -> Moved {
    let b0 = aabb(pos, w, h);
    collect(t, sh, b0, d, 0.0, buf);
    let e = slack(&b0);
    buf.retain(|o| !inside(&b0, o, e));
    slide(b0, d, buf, false)
}

fn slide(b0: Aabb, d: [f32; 3], buf: &[Aabb], was_on_ground: bool) -> Moved {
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

/// 世界の座標の箱（下の角 3 つ・上の角 3 つ）
pub type Aabb = [f32; 6];

/// 「触れているだけ」と見る重なり・すき間（f32 の丸めの分。遠い座標では広げる）
fn slack(b: &Aabb) -> f32 {
    b.iter().fold(1e-3f32, |e, v| e.max(v.abs() * 2.5e-7))
}

/// 座標 at の所で、動いた長さ got が、動かしたかった長さ want に足りないか（何かに当たった）。遠い座標では位置の引き算の丸めが 1e-4 を
/// 越えるので、幅は slack と同じ考え方（12/25 点検: x か z が 2048 を越える所で、クロスボウの花火が壁に当たったと数えられて目の前で爆発し、
/// TNT の横の速さが消えていた）
pub(super) fn blocked(at: f32, got: f32, want: f32) -> bool {
    (got - want).abs() > (at.abs() * 2.5e-7).max(1e-3)
}

/// 箱どうしの重なり（軸ごと。負はすき間）
fn overlap(a: &Aabb, o: &Aabb) -> [f32; 3] {
    [0, 1, 2].map(|i| (a[i + 3] - o[i]).min(o[i + 3] - a[i]))
}

pub fn inside(a: &Aabb, o: &Aabb, e: f32) -> bool {
    overlap(a, o).iter().all(|v| *v > e)
}

/// 箱 o から出るのにいちばん短い軸・向き・長さ（axes が false の軸は見ない）。同じ長さなら上下・x・z の順、＋の向き
fn way_out(b: &Aabb, o: &Aabb, axes: [bool; 3]) -> Option<(usize, f32, f32)> {
    let e = slack(b);
    let mut best: Option<(usize, f32, f32)> = None;
    for a in [1, 0, 2].into_iter().filter(|a| axes[*a]) {
        for (sign, need) in [(1.0f32, o[a + 3] - b[a]), (-1.0, b[a + 3] - o[a])] {
            if best.is_none_or(|x| need < x.2 - if x.0 == 1 { e } else { 0.0 }) {
                best = Some((a, sign, need));
            }
        }
    }
    best
}

/// ブロックの箱に埋まった体の押し出し。動かす量と、次の tick も続けて見るかを返す（動かなければ None）。
///
/// BDS 1.26.70.3 で測った（12/20 #1545 /srv/bulk/work/wedge-1545、12/23 #1610 gt-ops/src/OpEb.js・OpEc.js・OpEe.js）決まり:
/// - 埋まっている箱を 1 つずつ見て、その箱からいちばん短く出る軸（上下も）へ動かす。周りが空いているかは見ない
///   （行き先が別のブロックの中でも入る。少しすき間のある隣のブロックは止めない）
/// - 前の箱で x・z に抜けたら、次の箱はもう見ない。上へ抜けたときは、上に積んだ箱ならさらに上へ（幅 1.4 のゴーレムの足元に
///   2 段置くと 2 上がる）、横の箱なら横へも出る
/// - 逆向きの 2 つ（両側のブロックに掛かっている）は先の方だけ
/// - 出る向きにぴったり触れているブロックがあると動かない ＝ ピストンでガラスに埋められ、先が石のモブは、横が空いていても埋まったまま。
///   ただし直前の tick に動いた（押された・押し出された）ときは 1 回だけ越える（hop）: 牛 1.5 → 2.45（石の中）→ 1.55 で止まる・
///   幅 1 のすき間のゴーレム 0.5 → 0.7 → 0.3 で止まる
/// - 下へは床まで（低い天井に頭が入った牛は、床の上なら動かない）
/// - moving = ピストンで動いている途中のブロック。着くまで埋まりには数えず、出る向きを止めるだけ（BDS: レール・柵が動いてきてもモブは出ない）
pub fn depen(b: &Aabb, boxes: &[Aabb], moving: &[Aabb], hop: bool) -> Option<([f32; 3], bool)> {
    let e = slack(b);
    let mut v = [0.0f32; 3];
    for o in boxes.iter().filter(|o| inside(b, o, e)) {
        let m = [0, 1, 2, 3, 4, 5].map(|i| b[i] + v[i % 3]);
        let ov = overlap(&m, o);
        if ov[0] <= e || ov[2] <= e {
            continue;
        }
        let Some((a, sign, need)) = way_out(&m, o, [true, ov[1] > e, true]) else { continue };
        // 1 マスより長くは動かさない（BDS: 頭のマスに石を置いた幅 1.4 のゴーレムは、横へ 1.2 出ずに止まったまま）
        if v[a] * sign < 0.0 || need > 1.0 + e {
            continue;
        }
        // 丸めでまた重ならないよう、触れている幅の半分だけ余計に離す
        v[a] += sign * (need + e / 2.0);
    }
    // 出る向きに触れているブロック
    let mut hopped = false;
    for a in 0..3 {
        if v[a] == 0.0 {
            continue;
        }
        let (a1, a2) = ((a + 1) % 3, (a + 2) % 3);
        let gap = |o: &Aabb| if v[a] > 0.0 { o[a] - b[a + 3] } else { b[a] - o[a + 3] };
        let near = boxes.iter().chain(moving).filter(|o| overlap(b, o)[a1] > e && overlap(b, o)[a2] > e && gap(o) >= -e).map(gap).fold(f32::MAX, f32::min);
        if a == 1 && v[a] < 0.0 {
            v[a] = if near <= e { 0.0 } else { -(-v[a]).min(near) };
        } else if near <= e {
            if hop {
                hopped = true;
            } else {
                v[a] = 0.0;
            }
        }
    }
    (v != [0.0; 3]).then_some((v, !hopped))
}

/// 階段なら、隣の階段でできる角まで入れた当たりの箱。n = まっすぐな形の箱の数（階段は 2 つ。ほかのブロックでは調べない）
fn corner_boxes(t: &mut Terrain, sh: &Shared, p: [i32; 3], n: usize) -> Option<Vec<[f32; 6]>> {
    if n < 2 {
        return None;
    }
    let h = t.block(sh, p);
    let Conn::Stair(dir, top) = conn_of(sh, h) else { return None };
    Some(stair_shape(sh, &mut |q| t.block(sh, q), p, dir, top))
}

/// depen を、体のまわりのブロックで（pos = 足元の真ん中）。返すのは新しい位置と、次の tick も続けて見るか。
/// minecraft.wiki「Entity」の「固いブロックが体に入ってきたときは、外へは動けるが中へは動けない」は move_box の側
pub fn unstick(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, hop: bool) -> Option<([f32; 3], bool)> {
    let b = aabb(pos, w, h);
    let e = slack(&b);
    let mut boxes: Vec<Aabb> = vec![];
    let mut moving: Vec<Aabb> = vec![];
    let mut any = false;
    // 隣で触れているだけのブロックも要る（出る向きを止める）。下は落ちる先の 1 マス
    for x in (b[0] - e).floor() as i32..=(b[3] + e).floor() as i32 {
        for z in (b[2] - e).floor() as i32..=(b[5] + e).floor() as i32 {
            for y in (b[1] - 1.0).floor() as i32..=(b[4] + e).floor() as i32 {
                let bxs = t.walk_boxes(sh, [x, y, z]);
                if bxs.is_empty() {
                    continue;
                }
                // 足場は中に入れる（埋まった扱いにしない。前は中のモブを板の上へ 1.0 押し上げ、足場の柱を昇らせていた 12/20 運営）
                if is_scaffold_box(bxs) && is_scaffold(sh, t.block(sh, [x, y, z])) {
                    continue;
                }
                let going = is_moving(sh, t.block(sh, [x, y, z]));
                // 階段の角（collect と同じ形。前はまっすぐな階段の形のままで、外の角の空いた所を埋まっていると見て、豚や牛を押し戻した）
                let corner;
                let bxs = if let Some(c) = corner_boxes(t, sh, [x, y, z], bxs.len()) {
                    corner = c;
                    &corner[..]
                } else {
                    bxs
                };
                for bx in bxs {
                    let o = [x as f32 + bx[0], y as f32 + bx[1], z as f32 + bx[2], x as f32 + bx[3], y as f32 + bx[4], z as f32 + bx[5]];
                    // 下のマスから上へはみ出す箱（柵の 1.5）は、前と同じく埋まりに数えない
                    if (y as f32) < b[1].floor() && o[4] > b[1] + e {
                        continue;
                    }
                    if going {
                        moving.push(o);
                        continue;
                    }
                    any |= inside(&b, &o, e);
                    boxes.push(o);
                }
            }
        }
    }
    if !any {
        return None;
    }
    depen(&b, &boxes, &moving, hop).map(|(v, again)| ([pos[0] + v[0], pos[1] + v[1], pos[2] + v[2]], again))
}

/// ピストンに押された体の動き方
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Shoved {
    /// 先のブロックの手前で止まる（トロッコ・防具立て・人・落ちた物）
    Stop,
    /// モブ・ボート: 先のブロックの中まで押される（横へ出る方が短ければ横へ）
    Body,
    /// 先を見ない（エンドクリスタル）
    Through,
}

/// 押している箱のうち、いちばん遠くまで押す物と、その長さ（ax = 向きの軸・sg = 向き）
pub fn pushed_by(b: &Aabb, pushers: &[Aabb], ax: usize, sg: f32) -> Option<(Aabb, f32)> {
    let mut best: Option<(Aabb, f32)> = None;
    for o in pushers.iter().filter(|o| inside(b, o, 1e-4)) {
        let dv = if sg > 0.0 { o[ax + 3] - b[ax] } else { o[ax] - b[ax + 3] };
        if best.as_ref().is_none_or(|x| dv.abs() > x.1.abs()) {
            best = Some((*o, dv));
        }
    }
    best
}

/// ピストンのブロック by に dv 押される体が動く量（boxes = まわりの動かないブロック）。
/// BDS 1.26.70.3 で測った（12/23 #1610・gt-ops/src/OpEa.js・OpEd.js・OpEe.js。ピストンの前のマスを 0 とした位置）:
/// - 先が空き: みな押した面にそろう
/// - 先が石: トロッコ 1.51・防具立て 1.75・人 1.7（石の手前で止まる）。牛 2.45・ゾンビ 2.3 は石の中まで押される
/// - モブが横へ寄っていて、押したブロックから横へ出る方が短ければ、石の手前で止まって横へ出る（ゾンビ z 0.75 → 1.7, 1.3）。
///   上へ押されて天井につかえたときも同じ（ゾンビ・クリーパーは横へ 0.8）
/// - 押される前から別のブロックに埋まっているモブは、石の手前で止まる
pub fn shove_delta(b: &Aabb, by: &Aabb, ax: usize, dv: f32, boxes: &[Aabb], how: Shoved) -> [f32; 3] {
    let mut v = [0.0f32; 3];
    v[ax] = dv;
    if how == Shoved::Through {
        return v;
    }
    let e = slack(b);
    let (a1, a2) = ((ax + 1) % 3, (ax + 2) % 3);
    let mut free = dv.abs();
    for o in boxes {
        let ov = overlap(b, o);
        // 体の後ろの端より前から始まる箱だけ
        let ahead = if dv > 0.0 { o[ax] >= b[ax] - e } else { o[ax + 3] <= b[ax + 3] + e };
        if ov[a1] > e && ov[a2] > e && ahead {
            let gap = if dv > 0.0 { o[ax] - b[ax + 3] } else { b[ax] - o[ax + 3] };
            free = free.min((gap - e / 2.0).max(0.0));
        }
    }
    if free >= dv.abs() {
        return v;
    }
    v[ax] = free.copysign(dv);
    if how == Shoved::Body && !boxes.iter().any(|o| inside(b, o, e)) {
        let m = [0, 1, 2, 3, 4, 5].map(|i| b[i] + v[i % 3]);
        let mut axes = [true; 3];
        axes[ax] = false;
        match way_out(&m, by, axes) {
            Some((a, sign, need)) if need <= dv.abs() - free + e => v[a] = sign * (need + e / 2.0),
            _ => v[ax] = dv,
        }
    }
    v
}

/// 体の箱がどのブロックの箱にも当たらないか（スポナーの湧く場所）
pub fn box_free(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32) -> bool {
    let b = aabb(pos, w, h);
    let r = |i: usize| b[i].floor() as i32..=(b[i + 3] - 1e-3).floor() as i32;
    r(0).all(|x| {
        r(2).all(|z| {
            r(1).all(|y| {
                // 空気のマス（飛ぶモブの行き先と道はほとんどこれ）は、ここで済ませる。覚えを引くのは 1 マス 1 回
                let bxs = t.walk_boxes(sh, [x, y, z]);
                if bxs.is_empty() {
                    return true;
                }
                let o = [x as f32, y as f32, z as f32];
                let corner = corner_boxes(t, sh, [x, y, z], bxs.len());
                !corner.as_deref().unwrap_or(bxs).iter().any(|c| (0..3).all(|i| b[i] < o[i] + c[i + 3] - 1e-3 && b[i + 3] > o[i] + c[i] + 1e-3))
            })
        })
    })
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

/// 体の箱が溶岩のマスにかかるか（溶岩の深さは見ない）。下の端から inset 上・上の端から inset 下の間のマスを見る。
/// inset 0.4 なら溶岩の傷、0.001 なら触れているだけ（火の傷 1 と火）。BDS 1.26.70.3 12/26（bp/KaroLav1〜3・#1560）: 高さ 2.9 のゴーレムは
/// 3 段目の溶岩に、足が 0.5 で溶岩の傷・0.125〜0.375 で火の傷だけ・0 で何も無し。1.9 のゾンビ・スケルトンも 2 段目に 0.5 から。
/// 流れの深さ 2・4・6 とも同じ。水の中でも同じ。前は足もとしか見ず、頭の高さに浮かせた溶岩が効かなかった
pub fn body_lava(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, inset: f32) -> bool {
    let r = |c: f32| (c - w).floor() as i32..=(c + w).floor() as i32;
    let (lo, hi) = (pos[1] + inset, pos[1] + h - inset + 1e-4);
    lo <= hi && (lo.floor() as i32..=hi.floor() as i32).any(|y| r(pos[0]).any(|x| r(pos[2]).any(|z| matches!(t.kind(sh, [x, y, z]), Some(Kind::Lava)))))
}

/// 泡の柱に押される（#1566 資源2 のピグリントラップ: ソウルサンドの泡でゾンビピグリンを処理層のトライデントの下まで持ち上げる）。
/// 体の箱が触れている泡の柱のマスごとに、上向き（ソウルサンド）は速さを 0.06 ずつ足して 0.7 まで・下向き（マグマ）は 0.03 ずつ引いて -0.3 まで。
/// 柱のいちばん上（真上が空気）は、上向き 0.1 ずつ 1.8 まで・下向き -0.9 まで（Java の BubbleColumnBlock.entityInside → Entity.onInsideBubbleColumn・
/// onAboveBubbleCol と同じ式）。統合版の速さは minecraft.wiki「Bubble Column」: 上向き 約 14 ブロック/秒・下向き 約 6 ブロック/秒
/// （1 tick 0.7・0.3。水の抵抗のあとに足すので、次の tick はこの速さで動く）。押したら true
pub fn bubble_push(t: &mut Terrain, sh: &Shared, pos: [f32; 3], w: f32, h: f32, vel: &mut [f32; 3]) -> bool {
    bubble_push_with(&mut |p| t.block(sh, p), sh, pos, w, h, vel)
}

/// bubble_push のブロックの読み方を選べる形（落ちている物は Terrain を持たない: entities.rs）
pub fn bubble_push_with(get: &mut impl FnMut([i32; 3]) -> u32, sh: &Shared, pos: [f32; 3], w: f32, h: f32, vel: &mut [f32; 3]) -> bool {
    let r = w / 2.0 - 0.001;
    let lo = [(pos[0] - r).floor() as i32, (pos[1] + 0.001).floor() as i32, (pos[2] - r).floor() as i32];
    let hi = [(pos[0] + r).floor() as i32, (pos[1] + h - 0.001).floor() as i32, (pos[2] + r).floor() as i32];
    let mut hit = false;
    for y in lo[1]..=hi[1] {
        for x in lo[0]..=hi[0] {
            for z in lo[2]..=hi[2] {
                let b = get([x, y, z]);
                let Some(s) = sh.blocks.by_hash(b).filter(|s| s.name == "minecraft:bubble_column") else { continue };
                let down = s.states.get("drag_down").is_some_and(|v| matches!(v, crate::proto::nbt::Value::Byte(1)));
                let surface = get([x, y + 1, z]) == sh.air;
                vel[1] = match (down, surface) {
                    (false, false) => (vel[1] + 0.06).min(0.7),
                    (false, true) => (vel[1] + 0.1).min(1.8),
                    (true, false) => (vel[1] - 0.03).max(-0.3),
                    (true, true) => (vel[1] - 0.03).max(-0.9),
                };
                hit = true;
            }
        }
    }
    hit
}

#[cfg(test)]
mod scaffold_tests {
    use super::scaffold_collides;

    /// 上に立っている・上から落ちてくる体には板が当たる。中・下・横（足が上面より下）の体には当たらない
    #[test]
    fn top_only() {
        assert!(scaffold_collides(65.0, 64));
        assert!(scaffold_collides(65.4, 64));
        assert!(scaffold_collides(64.9995, 64));
        // 中にいる（足が板より下）: 素通り（前は埋まった扱いで板の上へ押し上げていた）
        assert!(!scaffold_collides(64.0, 64));
        assert!(!scaffold_collides(64.9, 64));
        // 横から歩いて来た（足が同じ高さ）
        assert!(!scaffold_collides(64.0, 64));
        // 下のマスにいる
        assert!(!scaffold_collides(63.0, 64));
    }
}

/// 足場とモブ（#1610 資源1: ガラスで囲った村人が足場を登って逃げた・#1388 モブが足場を乗り越える）。
/// 本物の Shared（バニラの表）の上で、Terrain の覚えにブロックを並べて試す
#[cfg(test)]
mod scaffold_mob_tests {
    use super::*;
    use crate::game::blocks::state;

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        Shared::new(None, cfg)
    }

    /// y=199 に石の床。足場を置く所を渡す（ほかは y=200 より上を空気で埋める）
    fn terrain(sh: &Shared, scaffolds: &[[i32; 3]]) -> Terrain {
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let scaf = state::of(&sh.blocks, "minecraft:scaffolding", &[]).unwrap();
        let mut t = Terrain::default();
        for x in -4..=8 {
            for z in -4..=4 {
                t.memo.insert([x, 199, z], stone);
                for y in 200..=206 {
                    t.memo.insert([x, y, z], sh.air);
                }
            }
        }
        for p in scaffolds {
            t.memo.insert(*p, scaf);
        }
        t
    }

    #[test]
    fn scaffolding_is_not_a_step_ladder_or_floor() {
        let sh = shared();
        // x=2 に足場の柱（2 段）
        let mut t = terrain(&sh, &[[2, 200, 0], [2, 201, 0]]);
        let mut buf = vec![];
        let (w, h) = (0.6, 1.95); // 村人
        // 1) 上の板は「立てる床」ではない（道探しで 1 マスの段差として乗らない）
        assert!(!t.standable(&sh, [2, 200, 0]));
        assert!(!t.standable(&sh, [2, 201, 0]));
        assert!(t.standable(&sh, [0, 199, 0]));
        assert!(!super::super::path::walkable(&mut t, &sh, [2, 202, 0], 2, false));
        assert!(!super::super::path::walkable(&mut t, &sh, [2, 201, 0], 2, false));
        // 道: 足場の向こう (4,200,0) へ、足場の上を通る道を作らない（通るなら足場の上 y=202 の点が入る）
        let route = super::super::path::find(&mut t, &sh, [0, 200, 0], [4, 200, 0], 2, false, 2000);
        assert!(route.iter().all(|p| p[1] == 200), "足場の上を道にした: {route:?}");
        // 2) 横から歩いてぶつかっても登らない（段差 0.6 で上がらない・ぶつかって止まる・高さはそのまま）
        let mut pos = [0.5f32, 200.0, 0.5];
        for _ in 0..60 {
            let m = move_box(&mut t, &sh, pos, w, h, [0.1, -0.08, 0.0], &mut buf, true);
            pos = m.pos;
        }
        assert!((pos[1] - 200.0).abs() < 1e-3, "足場で高さが変わった: {pos:?}");
        // 3) 中に入ったモブは埋まった扱いにしない（前は板の上へ 1.0 押し上げていた＝はしごのように昇った）
        assert_eq!(unstick(&mut t, &sh, [2.5, 200.0, 0.5], w, h, false), None);
        assert_eq!(unstick(&mut t, &sh, [2.5, 201.0, 0.5], w, h, false), None);
        // 4) 上から落ちてきたら板の上（202.0）で止まる（BDS 1.26.70.3: 上から落とした石は 1.0 で止まる）
        let m = move_box(&mut t, &sh, [2.5, 202.3, 0.5], w, h, [0.0, -0.5, 0.0], &mut buf, false);
        assert!((m.pos[1] - 202.0).abs() < 1e-3 && m.on_ground, "上に立てない: {:?}", m.pos);
    }
}

/// 段差を登る先の頭の上（#1610）
#[cfg(test)]
mod step_headroom_tests {
    use super::*;
    use crate::game::blocks::state;

    #[test]
    fn no_step_under_a_low_ceiling() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let slab = state::of(&sh.blocks, "minecraft:smooth_stone_slab", &[("minecraft:vertical_half", state::V::S("bottom"))]).unwrap();
        // (幅, 高さ, 段の上の空き) : 子供 0.98・大人 1.9。x=0 の段（下ハーフ）へ x+ から歩く。遠い座標（f32 が 1/64）でも
        for (w, h) in [(0.49f32, 0.98f32), (0.6, 1.9)] {
            for (ox, lid) in [(0, true), (0, false), (135808, true), (135808, false)] {
                let mut t = Terrain::default();
                for x in -2..=4 {
                    for z in -2..=2 {
                        for y in 199..=206 {
                            t.memo.insert([ox + x, y, z], if y == 199 { stone } else { sh.air });
                        }
                    }
                }
                let top = 200 + h.ceil() as i32;
                for z in -2..=2 {
                    t.memo.insert([ox, 200, z], slab);
                    if lid {
                        t.memo.insert([ox, top, z], stone);
                    }
                }
                let mut buf = vec![];
                let mut pos = [ox as f32 + 2.0, 200.0, 0.5];
                for _ in 0..40 {
                    pos = move_box(&mut t, &sh, pos, w, h, [-0.1, -0.08, 0.0], &mut buf, true).pos;
                }
                if lid {
                    assert!(pos[0] - w / 2.0 > ox as f32 + 0.96 && (pos[1] - 200.0).abs() < 1e-3, "石の下へ入った: {w} {ox} {pos:?}");
                } else {
                    assert!(pos[0] < ox as f32, "段を越えられない: {w} {ox} {pos:?}");
                }
            }
        }
    }
}

/// 柵・塀・板ガラスの形と、爆発の陰（投げた物・矢・見通しと同じ箱）。数は BDS 1.26.70.3 の実測（12/24 bp/KaroFn1・KaroEx1・KaroSh1）
#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::game::blocks::state::{self, V};

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap())
    }

    /// y=99 に石の床・上は空気
    fn ground(sh: &Shared) -> Terrain {
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let mut t = Terrain::default();
        for x in -5..=5 {
            for z in -5..=5 {
                for y in 97..=106 {
                    t.memo.insert([x, y, z], if y < 100 { stone } else { sh.air });
                }
            }
        }
        t
    }

    fn wall(sh: &Shared, north: &'static str, east: &'static str, south: &'static str) -> u32 {
        state::of(
            &sh.blocks,
            "minecraft:cobblestone_wall",
            &[("wall_connection_type_north", V::S(north)), ("wall_connection_type_east", V::S(east)), ("wall_connection_type_south", V::S(south))],
        )
        .unwrap()
    }

    /// 体の当たりは 1.5、投げた物の当たりは見た目の高さ
    #[test]
    fn fences_and_walls() {
        let sh = shared();
        let mut t = ground(&sh);
        let top = |b: &[[f32; 6]]| b.iter().map(|x| x[4]).fold(0.0, f32::max);
        let p = [0, 100, 0];
        for (name, body, clip, n) in [("minecraft:oak_fence", 1.5, 1.0, 3), ("minecraft:nether_brick_fence", 1.5, 1.0, 3), ("minecraft:glass_pane", 1.0, 1.0, 3), ("minecraft:stone", 1.0, 1.0, 1)] {
            let h = state::of(&sh.blocks, name, &[]).unwrap();
            for z in -1..=1 {
                t.memo.insert([0, 100, z], h);
            }
            let (a, b) = (shape_with(&sh, &mut |q| t.block(&sh, q), p, h), t.clip(&sh, p).into_owned());
            // 投げた物の当たりは、柱と腕を囲む 1 つの箱（端まで届く）
            assert_eq!((top(&a), top(&b), a.len(), b.len()), (body, clip, n, 1), "{name}");
            assert_eq!((b[0][2], b[0][5]), (0.0, 1.0), "{name}");
        }
        // 直角につながった柵は、隅まで当たる 1 つの箱（体の当たりは腕のまま）
        let f = state::of(&sh.blocks, "minecraft:oak_fence", &[]).unwrap();
        t.memo.insert([0, 100, -1], sh.air);
        t.memo.insert([1, 100, 0], f);
        t.memo.insert([0, 100, 0], f);
        t.memo.insert([0, 100, 1], f);
        assert_eq!(t.clip(&sh, p).into_owned(), vec![[0.375, 0.0, 0.375, 1.0, 1.0, 1.0]]);
        assert_eq!(shape_with(&sh, &mut |q| t.block(&sh, q), p, f).len(), 3);
        t.memo.insert([1, 100, 0], sh.air);
        // 塀は 1 つの箱: まっすぐは幅 0.375・投げた物の高さ 0.8125、柱があれば幅 0.5・高さ 1
        let w = wall(&sh, "short", "none", "short");
        t.memo.insert(p, w);
        assert_eq!(shape_with(&sh, &mut |q| t.block(&sh, q), p, w), vec![[0.3125, 0.0, 0.0, 0.6875, 1.5, 1.0]]);
        assert_eq!(t.clip(&sh, p).into_owned(), vec![[0.3125, 0.0, 0.0, 0.6875, 0.8125, 1.0]]);
        let w = wall(&sh, "none", "tall", "short");
        t.memo.insert(p, w);
        assert_eq!(t.clip(&sh, p).into_owned(), vec![[0.25, 0.0, 0.25, 1.0, 1.0, 1.0]]);
    }

    /// 飾り壺とコーラスの茎は、矢の当たりが体の当たりと違う（bp/KaroPot1・KaroAr1）
    #[test]
    fn pot_and_chorus_clip() {
        let sh = shared();
        let p = [0, 100, 0];
        let mut t = ground(&sh);
        t.memo.insert(p, state::of(&sh.blocks, "minecraft:decorated_pot", &[]).unwrap());
        assert_eq!(t.clip(&sh, p).into_owned(), vec![[0.0625, 0.0, 0.0625, 0.9375, 1.0, 0.9375]]);
        assert!(t.boxes(&sh, p).iter().all(|b| b[0] < 0.05 && b[3] > 0.95));
        for (down, up, lo, hi) in [(false, false, 0.125, 0.875), (true, false, 0.0, 0.875), (true, true, 0.0, 1.0)] {
            t.memo.insert(p, state::of(&sh.blocks, "minecraft:chorus_plant", &[("minecraft:connection_down", V::B(down)), ("minecraft:connection_up", V::B(up)), ("minecraft:connection_east", V::B(true))]).unwrap());
            assert_eq!(t.clip(&sh, p).into_owned(), vec![[0.125, lo, 0.125, 0.875, hi, 0.875]]);
        }
    }

    /// 柵は、横に並んだゲートとだけつながる（ゲートの向きと直角の側）
    #[test]
    fn fence_beside_gate() {
        let sh = shared();
        let fence = state::of(&sh.blocks, "minecraft:oak_fence", &[]).unwrap();
        for (dir, z, on) in [("north", 1, false), ("east", 1, true), ("west", -1, true), ("south", -1, false)] {
            let mut t = ground(&sh);
            t.memo.insert([0, 100, 0], fence);
            t.memo.insert([0, 100, z], state::of(&sh.blocks, "minecraft:fence_gate", &[("minecraft:cardinal_direction", V::S(dir))]).unwrap());
            let b = t.clip(&sh, [0, 100, 0]).into_owned();
            assert_eq!((b.len(), b[0][2] == 0.0 || b[0][5] == 1.0), (1, on), "{dir}");
        }
    }

    /// 階段の角（数は BDS 1.26.70.3 の落とし物: bp/KaroSt1 の「階段角外」「階段角内」）と、矢の当たりはまっすぐのまま
    #[test]
    fn stair_corners() {
        let sh = shared();
        let st = |d: i32, ud: bool| state::of(&sh.blocks, "minecraft:oak_stairs", &[("weirdo_direction", V::I(d as _)), ("upside_down_bit", V::B(ud))]).unwrap();
        let p = [0, 100, 0];
        let shape = |put: &[([i32; 3], u32)]| {
            let mut t = ground(&sh);
            for (q, h) in put {
                t.memo.insert(*q, *h);
            }
            (shape_with(&sh, &mut |q| t.block(&sh, q), p, put[0].1), t.clip(&sh, p).into_owned())
        };
        let low = [0.0, 0.0, 0.0, 1.0, 0.5, 1.0];
        let straight = vec![low, [0.5, 0.5, 0.0, 1.0, 1.0, 1.0]];
        // 東が高い階段 1 つ
        assert_eq!(shape(&[(p, st(0, false))]), (straight.clone(), straight.clone()));
        // 東隣が南向き: 高いのは南東の 1/4 だけ
        let (a, b) = shape(&[(p, st(0, false)), ([1, 100, 0], st(2, false))]);
        assert_eq!((a, b), (vec![low, [0.5, 0.5, 0.5, 1.0, 1.0, 1.0]], straight.clone()));
        // 西隣が南向き: 南西の 1/4 も高い
        let (a, b) = shape(&[(p, st(0, false)), ([-1, 100, 0], st(2, false))]);
        assert_eq!((a, b), (vec![low, [0.5, 0.5, 0.0, 1.0, 1.0, 1.0], [0.0, 0.5, 0.5, 0.5, 1.0, 1.0]], straight.clone()));
        // 角になる先の隣が自分と同じ向きなら、まっすぐ（外は北・内は南を見る）
        assert_eq!(shape(&[(p, st(0, false)), ([1, 100, 0], st(2, false)), ([0, 100, -1], st(0, false))]).0, straight);
        assert_eq!(shape(&[(p, st(0, false)), ([-1, 100, 0], st(2, false)), ([0, 100, 1], st(0, false))]).0, straight);
        // 上下が違う階段とは角にならない
        assert_eq!(shape(&[(p, st(0, false)), ([1, 100, 0], st(2, true))]).0, straight);
        // 逆さ
        assert_eq!(shape(&[(p, st(3, true))]).0, vec![[0.0, 0.5, 0.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0, 0.5, 0.5]]);
    }

    /// 物陰の爆発で人が受ける傷（強さ 2・3 マス西・床から 0.5 上。壁は人のすぐ西）
    #[test]
    fn blast_cover() {
        let sh = shared();
        let of = |n: &str| state::of(&sh.blocks, n, &[]).unwrap();
        let slab = state::of(&sh.blocks, "minecraft:smooth_stone_slab", &[("minecraft:vertical_half", V::S("bottom"))]).unwrap();
        let col = |h: u32, n: i32| (-1..=1).flat_map(move |z| (0..n).map(move |y| ([-1, 100 + y, z], h))).collect::<Vec<_>>();
        let walls = vec![([-1, 100, -1], wall(&sh, "none", "none", "short")), ([-1, 100, 0], wall(&sh, "short", "none", "short")), ([-1, 100, 1], wall(&sh, "short", "none", "none"))];
        for (name, blocks, want) in [
            ("なし", vec![], 5.159),
            ("石 1 段", col(of("minecraft:stone"), 1), 1.703),
            ("石 2 段", col(of("minecraft:stone"), 2), 1.0),
            ("上だけ", vec![([-1, 101, 0], of("minecraft:stone"))], 3.303),
            ("ハーフ", col(slab, 1), 3.303),
            ("柵 1 段", col(of("minecraft:oak_fence"), 1), 1.952),
            ("柵 2 段", col(of("minecraft:oak_fence"), 2), 1.0),
            ("板ガラス 2 段", col(of("minecraft:glass_pane"), 2), 1.0),
            ("葉 2 段", col(of("minecraft:oak_leaves"), 2), 1.0),
            ("塀 1 段", walls, 2.471),
        ] {
            let mut t = ground(&sh);
            for (p, h) in blocks {
                t.memo.insert(p, h);
            }
            let (c, feet) = ([-2.5, 100.5, 0.5], [0.5, 100.0, 0.5]);
            let near = 1.0 - (0..3).map(|i| (feet[i] - c[i] as f32).powi(2)).sum::<f32>().sqrt() / 4.0;
            let i = near * super::super::thrown::seen(&mut t, &sh, c, feet, 0.6, 1.8);
            let dmg = (i * i + i) / 2.0 * 28.0 + 1.0;
            assert!((dmg - want).abs() < 0.01, "{name}: {dmg}（BDS {want}）");
        }
    }
}

/// 埋まったトロッコ（#1560）。数は BDS 1.26.70.3 の実測（12/23 gt-ops/src/CpA1.js・CpP2.js）
#[cfg(test)]
mod cart_tests {
    use super::*;
    use crate::game::blocks::state;

    /// 人が 0.1 ずつ押す（地面で半分になる）のを n tick。返すのは x と y
    fn pushed(blocks: &[([i32; 3], &str)], x: f32, n: usize) -> [f32; 2] {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let mut t = Terrain::default();
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        for x in -2..=5 {
            for z in -2..=3 {
                t.memo.insert([x, 99, z], stone);
                for y in [98, 100, 101, 102] {
                    t.memo.insert([x, y, z], sh.air);
                }
            }
        }
        for (p, b) in blocks {
            t.memo.insert(*p, state::of(&sh.blocks, b, &[]).unwrap());
        }
        let (mut pos, mut v, mut buf) = ([x, 100.0, 0.5], 0.0f32, vec![]);
        for _ in 0..n {
            v = (v + 0.1) * 0.5;
            pos = move_cart(&mut t, &sh, pos, 0.98, 0.7, [v, -0.04, 0.0], &mut buf).pos;
        }
        [pos[0], pos[1]]
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (0..2).all(|i| (a[i] - b[i]).abs() < 2e-3)
    }

    #[test]
    fn slides_inside_blocks_and_stops_at_the_next() {
        for b in ["minecraft:stone", "minecraft:glass", "minecraft:soul_sand", "minecraft:smooth_stone_slab", "minecraft:oak_fence", "minecraft:white_carpet"] {
            let one = [([0, 100, 0], b)];
            let two = [([0, 100, 0], b), ([1, 100, 0], b)];
            // 真ん中より手前に埋まっていても、奥へも外へも動く（0.3 → 0.35 → 0.425 → 0.5125 → 0.606）
            assert!(near(pushed(&one, 0.3, 1), [0.35, 100.0]), "{b}");
            assert!(near(pushed(&one, 0.3, 4), [0.606, 100.0]), "{b}");
            // 先のブロックの手前（0.51）で止まる。低い物にも登らない
            assert!(near(pushed(&two, 0.3, 10), [0.51, 100.0]), "{b}: {:?}", pushed(&two, 0.3, 10));
        }
    }

    #[test]
    fn stops_before_the_block_that_moves_with_it() {
        let cell = |x: f32| [x, 0.0, 0.0, x + 1.0, 1.0, 1.0];
        for (w, h, to) in [(0.98, 0.7, 0.51), (0.5, 1.975, 0.75)] {
            let b = aabb([0.5, 0.0, 0.5], w, h);
            let (by, dv) = pushed_by(&b, &[cell(0.0), cell(1.0)], 0, 1.0).unwrap();
            let v = shove_delta(&b, &by, 0, dv, &[cell(1.0)], Shoved::Stop);
            assert!((0.5 + v[0] - to).abs() < 2e-3 && v[1] == 0.0 && v[2] == 0.0, "{v:?}");
        }
    }
}

#[cfg(test)]
mod void_floor_tests {
    use super::*;

    /// 奈落の床: 上から来た体は、速くても下限の 40 マス下で止まる。床より下に置かれた体は落ち続ける
    #[test]
    fn stops_from_above_only() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let (mut t, mut buf) = (Terrain::default(), vec![]);
        for (d, y) in [(0, -104.0f32), (1, -40.0), (2, -40.0)] {
            let _dim = crate::game::dim::enter(d);
            let m = move_box(&mut t, &sh, [0.5, y + 1.3, 0.5], 1.4, 2.9, [0.1, -3.5, 0.0], &mut buf, false);
            assert!(m.on_ground && !m.hit_wall && (m.pos[1] - y).abs() < 1e-3 && (m.pos[0] - 0.6).abs() < 1e-3, "次元 {d}: {:?}", m.pos);
            let m = move_box(&mut t, &sh, [0.5, y, 0.5], 0.6, 1.9, [0.1, -0.08, 0.0], &mut buf, true);
            assert!(m.on_ground && !m.hit_wall && (m.pos[1] - y).abs() < 1e-3, "次元 {d}: {:?}", m.pos);
            let m = move_box(&mut t, &sh, [0.5, y - 1.5, 0.5], 0.6, 1.9, [0.0, -1.0, 0.0], &mut buf, false);
            assert!(!m.on_ground && (m.pos[1] - (y - 2.5)).abs() < 1e-3, "次元 {d}: {:?}", m.pos);
        }
    }
}

#[cfg(test)]
mod embedded_clip_tests {
    use super::*;

    /// 幅 1 の壁（x 0〜1）に 0.3 埋まったモブ（x 0.7〜2.7）: 壁の方へは何 tick 押しても進まない・離れる方へは動ける（#1578）
    #[test]
    fn embedded_cannot_go_deeper_or_through() {
        let wall = [[0.0, 0.0, 0.0, 1.0, 3.0, 1.0], [0.0, 0.0, 1.0, 1.0, 3.0, 2.0], [0.0, 0.0, -1.0, 1.0, 3.0, 0.0]];
        let mut b = [0.7f32, 0.0, 0.0, 2.7, 2.0, 1.0];
        for _ in 0..20 {
            let dx = clip(0, &b, &wall, -0.3);
            shift(&mut b, 0, dx);
        }
        assert!((b[0] - 0.7).abs() < 1e-5, "壁の中へ進んだ: {:?}", b);
        assert!((clip(0, &b, &wall, 0.3) - 0.3).abs() < 1e-6);
        // 壁の向こう側（真ん中が壁の真ん中より左）に埋まっていれば、左へは出られる・右へは入れない
        let c = [-1.7f32, 0.0, 0.0, 0.3, 2.0, 1.0];
        assert!((clip(0, &c, &wall, -0.3) + 0.3).abs() < 1e-6);
        assert_eq!(clip(0, &c, &wall, 0.3), 0.0);
        // 埋まっていない箱は今まで通り手前で止まる
        let e = [1.0f32, 0.0, 0.0, 2.0, 2.0, 1.0];
        assert_eq!(clip(0, &e, &wall, -0.5), 0.0);
        let f = [1.2f32, 0.0, 0.0, 2.2, 2.0, 1.0];
        assert!((clip(0, &f, &wall, -0.5) + 0.2).abs() < 1e-5);
    }
}

/// 埋まった体の押し出し・ピストンの押し方（#1545・#1610）。数は BDS 1.26.70.3 の実測（12/20・12/23）
#[cfg(test)]
mod depen_tests {
    use super::*;

    fn cell(x: i32, y: i32, z: i32) -> Aabb {
        [x as f32, y as f32, z as f32, x as f32 + 1.0, y as f32 + 1.0, z as f32 + 1.0]
    }
    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.01)
    }
    /// 何 tick か続けて、止まった所。床（y −1）つき
    fn settle(mut p: [f32; 3], w: f32, h: f32, cells: &[[i32; 3]], mut hop: bool) -> [f32; 3] {
        let mut boxes: Vec<Aabb> = cells.iter().map(|c| cell(c[0], c[1], c[2])).collect();
        for x in -3..=4 {
            for z in -3..=4 {
                boxes.push(cell(x, -1, z));
            }
        }
        for _ in 0..40 {
            match depen(&aabb(p, w, h), &boxes, &[], hop) {
                Some((v, again)) => {
                    p = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
                    hop = again;
                }
                None => hop = false,
            }
        }
        p
    }

    #[test]
    fn partly_covered_goes_out() {
        // 0.1 だけ掛かる: 牛・ゾンビ・ゴーレムはその軸だけ外へ
        assert!(near(settle([1.35, 0.0, 0.5], 0.9, 1.3, &[[0, 0, 0]], false), [1.45, 0.0, 0.5]));
        assert!(near(settle([0.5, 0.0, 1.1], 0.6, 1.9, &[[0, 0, 0]], false), [0.5, 0.0, 1.3]));
        assert!(near(settle([1.6, 0.0, 0.5], 1.4, 2.7, &[[0, 0, 0]], false), [1.7, 0.0, 0.5]));
        // 幅 1.61 の墓守（#1545）: 横へ 0.305・足元の真ん中なら上へ 1.0
        assert!(near(settle([0.5, 0.0, 0.5], 1.61, 1.68, &[[1, 0, 0]], false), [0.195, 0.0, 0.5]));
        assert!(near(settle([0.5, 0.0, 0.5], 1.61, 1.68, &[[0, 0, 0]], false), [0.5, 1.0, 0.5]));
        // 足元に 2 段: ゴーレムは 2 上がる
        assert!(near(settle([0.5, 0.0, 0.5], 1.4, 2.7, &[[0, 0, 0], [0, 1, 0]], false), [0.5, 2.0, 0.5]));
    }

    #[test]
    fn head_in_block() {
        // 頭のマスに石: 牛は下が短いが床があるので動かない・ゾンビは横へ
        assert!(near(settle([0.5, 0.0, 0.5], 0.9, 1.3, &[[0, 1, 0]], false), [0.5, 0.0, 0.5]));
        assert!(near(settle([0.5, 0.0, 0.5], 0.6, 1.9, &[[0, 1, 0]], false), [1.3, 0.0, 0.5]));
        // 幅 1.4 のゴーレムは出るのに 1 マスより長いので動かない
        assert!(near(settle([0.5, 0.0, 0.5], 1.4, 2.7, &[[0, 1, 0]], false), [0.5, 0.0, 0.5]));
        // 足元と横: 上と横の両方へ
        assert!(near(settle([0.5, 0.0, 0.5], 1.4, 2.7, &[[0, 0, 0], [-1, 0, 0]], false), [0.7, 1.0, 0.5]));
    }

    #[test]
    fn gap_settles_on_one_side() {
        // 幅 1 のすき間: 0.5 → 0.7 → 0.3 で止まる（行ったり来たりしない）
        assert!(near(settle([0.5, 0.0, 0.5], 1.4, 2.7, &[[-1, 0, 0], [1, 0, 0]], false), [0.3, 0.0, 0.5]));
        // すでに片方に触れて止まっている所へもう片方を置いても動かない（wedge-1545 still2）
        assert!(near(settle([0.805, 0.0, 0.5], 1.61, 1.68, &[[-1, 0, 0], [1, 0, 0]], false), [0.805, 0.0, 0.5]));
        // すき間のある隣のブロックの中へは入り、1 回戻って止まる（牛 0.7 → 1.45 → 0.55）
        assert!(near(settle([0.7, 0.0, 0.5], 0.9, 1.3, &[[0, 0, 0], [1, 0, 0]], false), [0.55, 0.0, 0.5]));
    }

    /// 上へ押されて天井に頭が入った牛: 足元のガラスがまだ動いている途中でも、下へは出ない（BDS 1.26.70.3: 3 のまま）
    #[test]
    fn moving_block_is_a_floor_but_not_a_burial() {
        let b = aabb([0.5, 1.0, 0.5], 0.9, 1.3);
        assert_eq!(depen(&b, &[cell(0, 2, 0)], &[cell(0, 0, 0)], true), None);
        assert_eq!(depen(&b, &[], &[cell(0, 1, 0)], false), None);
    }

    /// ピストンの前のマス 0 のガラスが 1 へ動く。先（マス 2）は石 2 段
    fn piston(p: [f32; 3], w: f32, h: f32, how: Shoved, ahead: &[[i32; 3]]) -> [f32; 3] {
        let boxes: Vec<Aabb> = ahead.iter().map(|c| cell(c[0], c[1], c[2])).collect();
        let b = aabb(p, w, h);
        let (by, dv) = pushed_by(&b, &[cell(1, 0, 0)], 0, 1.0).unwrap();
        let v = shove_delta(&b, &by, 0, dv, &boxes, how);
        [p[0] + v[0], p[1] + v[1], p[2] + v[2]]
    }

    #[test]
    fn piston_into_wall() {
        let wall = [[2, 0, 0], [2, 1, 0]];
        // 止まる物: トロッコ 1.51・防具立て 1.75・人 1.7
        assert!(near(piston([1.5, 0.0, 0.5], 0.98, 0.7, Shoved::Stop, &wall), [1.51, 0.0, 0.5]));
        assert!(near(piston([1.5, 0.0, 0.5], 0.5, 1.975, Shoved::Stop, &wall), [1.75, 0.0, 0.5]));
        assert!(near(piston([1.5, 0.0, 0.5], 0.6, 1.8, Shoved::Stop, &wall), [1.7, 0.0, 0.5]));
        // モブ: 石の中まで押され、次の tick に戻ってガラスの中で止まる（横は空いている）
        let glass = [[1, 0, 0], [2, 0, 0], [2, 1, 0]];
        for (w, h, to, rest) in [(0.9, 1.3, 2.45, 1.55), (0.6, 1.9, 2.3, 1.7)] {
            let p = piston([1.5, 0.0, 0.5], w, h, Shoved::Body, &wall);
            assert!(near(p, [to, 0.0, 0.5]), "{p:?}");
            let q = settle(p, w, h, &glass, true);
            assert!(near(q, [rest, 0.0, 0.5]), "{q:?}");
        }
        // 横へ寄っていれば横へ出る
        assert!(near(piston([1.5, 0.0, 0.75], 0.6, 1.9, Shoved::Body, &wall), [1.7, 0.0, 1.3]));
        // 先が空いていれば押した面にそろう（低い石が横にあっても）
        for how in [Shoved::Stop, Shoved::Body, Shoved::Through] {
            assert!(near(piston([1.5, 0.0, 0.5], 0.9, 1.3, how, &[[1, 0, 1]]), [2.45, 0.0, 0.5]));
        }
        // 前から横の石に埋まっているモブは手前で止まる
        assert!(near(piston([1.72, 0.0, 0.3], 1.4, 2.7, Shoved::Body, &[[3, 0, 0], [1, 0, -1]]), [2.3, 0.0, 0.3]));
    }

    /// 遠い座標（f32 の丸めが 0.0005 ほど）でも、出たあとに揺れない
    #[test]
    fn far_away_is_stable() {
        let x = 8191;
        let boxes = [cell(x, 0, 0), cell(x + 1, 0, 0)];
        let mut p = [x as f32 + 0.5, 0.0, 0.5];
        let (mut hop, mut moves) = (false, 0);
        for _ in 0..20 {
            match depen(&aabb(p, 0.9, 1.3), &boxes, &[], hop) {
                Some((v, again)) => {
                    p = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
                    hop = again;
                    moves += 1;
                }
                None => hop = false,
            }
        }
        assert!(moves <= 3, "{moves} 回動いた: {p:?}");
    }
}

/// ボーダーの柱（12/25 #1641）。数は BDS 1.26.70.3 の bp/KaroBord1
#[cfg(test)]
mod border_wall_tests {
    use super::*;

    /// z = at の 1 列が全部ボーダー
    fn row(at: i32) -> impl Fn(i32, i32) -> Option<border::Cols> + Copy {
        move |_, cz| {
            (cz == at >> 4).then(|| {
                let mut c: border::Cols = [0; 16];
                c[(at & 15) as usize] = 0xffff;
                c
            })
        }
    }

    /// collect と同じ範囲で柱を集めて、1 tick 動かす
    fn step(pos: [f32; 3], w: f32, h: f32, d: [f32; 3], at: i32, ground: bool) -> Moved {
        // ボートは幅 1.0 の箱で動き、足りない 0.2 ずつは柱のほうを広げる
        let wide = (w - 1.0).max(0.0) / 2.0;
        let b = aabb(pos, w.min(1.0), h);
        let mut buf = vec![];
        let (lo, hi) = ([0, 2].map(|i| b[i].min(b[i] + d[i]) - 0.01), [0, 2].map(|i| b[i + 3].max(b[i + 3] + d[i]) + 0.01));
        border_walls(&b, lo, hi, wide, row(at), &mut buf);
        slide(b, d, &buf, ground)
    }

    #[test]
    fn bodies_stop_where_bds_stops_them() {
        // 幅・高さ → 止まる z（豚・ゾンビ・ボート・TNT）。遅い歩きでも、1 tick に 3 動く勢いでも同じ
        for (w, h, rest) in [(0.9, 0.9, -0.45), (0.6, 1.9, -0.3), (1.4, 0.455, -0.7), (0.98, 0.98, -0.49)] {
            for v in [0.1, 0.9, 3.0] {
                let mut p = [3.5, 104.0, -4.0];
                let mut hit = false;
                for _ in 0..60 {
                    let m = step(p, w, h, [0.0, 0.0, v], 0, true);
                    p = m.pos;
                    hit |= m.hit_wall;
                }
                assert!((p[2] - rest).abs() < 1e-3 && hit, "幅 {w}・速さ {v}: {p:?}");
                assert_eq!(p[1], 104.0, "段差のように登った");
            }
            // 反対側から
            let mut p = [3.5, 104.0, 5.0];
            for _ in 0..60 {
                p = step(p, w, h, [0.0, 0.0, -0.4], 0, true).pos;
            }
            assert!((p[2] - (1.0 - rest)).abs() < 1e-3, "{p:?}");
            // 触れたまま、壁に沿って動ける
            let q = step(p, w, h, [0.2, 0.0, -0.4], 0, true).pos;
            assert!((q[0] - 3.7).abs() < 1e-3 && (q[2] - p[2]).abs() < 1e-3, "{p:?} → {q:?}");
        }
        // 幅 1 の水路で柱に寄って置いたボート（本当の幅では重なっている）も、動ける
        let q = step([3.5, 104.0, -0.5], 1.4, 0.455, [0.2, 0.0, 0.1], 0, true).pos;
        assert!((q[0] - 3.7).abs() < 1e-3 && (q[2] + 0.5).abs() < 1e-3, "{q:?}");
        // 落とした物（体の箱 0.25）
        let mut z = -4.0f32;
        for _ in 0..40 {
            z += stop_at_walls([3.5, z], 0.125, [0.0, 0.9], row(0))[1];
        }
        assert!((z + 0.125).abs() < 1e-3, "{z}");
        // 柱から離れた所・壁に沿った動きはそのまま
        assert_eq!(stop_at_walls([3.5, -4.0], 0.125, [0.3, 0.9], row(0)), [0.3, 0.9]);
        assert_eq!(stop_at_walls([3.5, -0.125], 0.125, [0.3, 0.2], row(0)), [0.3, 0.0]);
    }

    /// 壁に触れたまま落ちる・跳べる。もう柱の中にいる体も落ちて、外へは出られる。遠い座標（f32 の丸めが 0.016）でも同じ
    #[test]
    fn walls_never_hold_a_body_up() {
        for (at, x) in [(0, 3.5), (215360, -152734.5)] {
            for off in [-0.3f32, -0.2, 0.2, 0.5, 0.8, 1.3] {
                let p = [x, 104.0, at as f32 + off];
                for vz in [-0.1, 0.0, 0.1] {
                    let down = step(p, 0.6, 1.9, [0.0, -0.5, vz], at, false);
                    assert!((down.pos[1] - 103.5).abs() < 1e-3 && !down.on_ground, "{off} {vz} {:?}", down.pos);
                    assert!((step(p, 0.6, 1.9, [0.0, 0.42, vz], at, false).pos[1] - 104.42).abs() < 1e-3);
                }
            }
            let mut p = [x, 104.0, at as f32 + 0.2];
            for _ in 0..12 {
                p = step(p, 0.6, 1.9, [0.0, 0.0, -0.1], at, true).pos;
            }
            assert!(p[2] < at as f32 - 0.9, "中から出られない: {p:?}");
        }
    }

    #[test]
    fn sight_is_cut_by_a_column() {
        let c = |a, b| crosses_border(a, b, row(0));
        assert!(c([3.5, -5.5], [3.5, 5.0]));
        assert!(c([3.5, 5.0], [3.5, -5.5]));
        assert!(c([-20.3, -30.2], [14.7, 3.1]), "斜め・チャンクをまたぐ");
        // こちら側どうし・壁に沿った線・1 マス
        assert!(!c([3.5, -5.5], [3.5, -0.1]));
        assert!(!c([-20.3, -0.5], [30.7, -0.5]));
        assert!(!c([3.5, 1.2], [9.5, 7.0]));
        assert!(!c([3.5, -5.5], [3.6, -5.4]));
        // 1 本だけの柱: 横を通る線は切れない
        let one = |_: i32, cz: i32| {
            (cz == 0).then(|| {
                let mut c: border::Cols = [0; 16];
                c[0] = 1 << 3;
                c
            })
        };
        assert!(crosses_border([3.5, -3.0], [3.5, 3.0], one));
        assert!(!crosses_border([4.5, -3.0], [4.5, 3.0], one));
        assert!(!crosses_border([2.5, -3.0], [2.9, 3.0], one));
    }
}

#[cfg(test)]
mod own_dim_tests {
    use super::*;

    /// 覚えは、呼ぶ側の今の次元（dim::current）でなく、自分の次元のブロックを読む（12/25 #1560: 地上のブロックがネザーの覚えに残った）
    #[test]
    fn reads_its_own_dimension() {
        let _ = crate::data::vanilla();
        let mut sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let root = std::env::temp_dir().join(format!("karo-owndim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("region")).unwrap();
        std::fs::write(root.join("kwf.json"), r#"{"format":"kwf","version":1,"source":"new"}"#).unwrap();
        let w = crate::world::source::KwfWorld::open(&root, &sh.blocks).unwrap();
        sh.worlds = (0..crate::game::dim::SLOTS).map(|s| w.in_dim(crate::game::dim::of_slot(s))).collect();
        for d in [0, 1] {
            assert!(sh.worlds[d].install_generated(crate::world::bedrock::ChunkPos { x: 0, z: 0, dim: d as i32 }, vec![(4, vec![sh.air; 4096], None)], vec![0; 512], &sh.blocks, sh.fallback_block));
        }
        let stone = crate::game::blocks::state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        assert!(sh.worlds[1].set_block([8, 70, 8], stone, &sh.blocks, sh.air, sh.fallback_block));
        let (a, c) = ([4.5, 70.5, 8.5], [12.5, 70.5, 8.5]);
        // 今の次元は地上のまま
        let mut nether = Terrain::default();
        nether.sync(sh.worlds.get(1));
        assert!(!sees(&mut nether, &sh, a, c));
        assert_eq!(nether.block(&sh, [8, 70, 8]), stone);
        let mut ground = Terrain::default();
        ground.sync(sh.worlds.first());
        let _dim = crate::game::dim::enter(1);
        assert!(sees(&mut ground, &sh, a, c));
        let _ = std::fs::remove_dir_all(&root);
    }
}
