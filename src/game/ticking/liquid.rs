//! 水・溶岩（dragonfly の block/liquid.go・water.go・lava.go をそのまま写した）。
//! 深さ depth は 1〜8（8 が水源）。水は 5 tick、溶岩は 30 tick ごとに広がる（ネザーは無い）。
//! 下へ優先、低い所への近道を探して流れる、水源 2 つに挟まれた所は無限水源、溶岩と水で丸石・黒曜石・石・玄武岩。

use super::kind::{Info, Liq, K};
use super::{add, Tk, FACES, HORIZ, UNLOADED};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct L {
    pub t: Liq,
    pub depth: i32,
    pub falling: bool,
    pub still: bool,
}

impl L {
    fn with(self, depth: i32, falling: bool) -> L {
        L { depth, falling, still: false, ..self }
    }
    fn source(self) -> bool {
        self.depth == 8 && !self.falling
    }
    /// 1 マスで減る深さ（溶岩は地上 2・ネザー 1。ネザーの溶岩は水と同じだけ遠くへ流れる）
    fn decay(self) -> i32 {
        match self.t {
            Liq::Water => 1,
            Liq::Lava if crate::game::dim::current() == crate::game::dim::NETHER => 1,
            Liq::Lava => 2,
        }
    }
}

/// 広がるまでの tick（水 5・溶岩 30、ネザーの溶岩 10。dragonfly の time.Second/4 と Overworld.LavaSpreadDuration、
/// ネザーはバニラの 10 tick）。次元は今の処理の次元（ブロックの更新は次元ごとに dim::enter して動く）
pub fn delay(t: Liq) -> u64 {
    match t {
        Liq::Water => 5,
        Liq::Lava if crate::game::dim::current() == crate::game::dim::NETHER => 10,
        Liq::Lava => 30,
    }
}

pub(super) fn of(tk: &Tk, rid: u32) -> Option<L> {
    tk.k.liq(rid).map(|(t, depth, falling, still)| L { t, depth, falling, still })
}

fn rid(tk: &Tk, l: L) -> u32 {
    tk.k.liquid_rid(l.t, l.depth, l.falling, l.still)
}

/// 水を含めるか（dragonfly の CanDisplace）
pub fn can_displace(i: &Info, t: Liq, depth: i32, falling: bool) -> bool {
    if t != Liq::Water {
        return false;
    }
    match i.disp {
        1 => depth == 8 && !falling,
        2 => true,
        3 => depth == 8,
        _ => false,
    }
}

/// 水を含むブロックの、その向きがふさがっているか（ハーフの下・階段の固い面）
fn side_closed(tk: &mut Tk, pos: [i32; 3], side: [i32; 3]) -> bool {
    let r = tk.get(pos);
    let i = tk.info(r);
    if i.disp == 0 {
        return false;
    }
    let n = crate::game::blocks::state::short(&tk.sh.blocks, r);
    if i.disp == 3 {
        let top = crate::game::blocks::state::get_s(&tk.sh.blocks, r, "minecraft:vertical_half") == Some("top");
        return !top && side[1] == pos[1] - 1;
    }
    if n.ends_with("_stairs") {
        let d = [side[0] - pos[0], side[1] - pos[1], side[2] - pos[2]];
        let face = FACES.iter().position(|f| *f == d).unwrap_or(0);
        return tk.sh.tables.blocks.get(&r).is_some_and(|b| b.solid[face]);
    }
    false
}

/// 固まる・凍るかだけ見る（流れる予約はしない）
pub fn settle(tk: &mut Tk, p: [i32; 3], r: u32) -> bool {
    let Some(l) = of(tk, r) else { return false };
    if l.t == Liq::Lava { harden_lava(tk, p, l, None) } else { freeze(tk, p) }
}

/// 青氷に横から触れた水は、もろい氷になる（minecraft.wiki「Brittle Ice」: When water touches a block of blue ice horizontally,
/// the water is replaced with brittle ice。BDS 1.26.70.3 12/22・bp/Tickfl: 流れてきた水が、着いてすぐ変わった）
fn freeze(tk: &mut Tk, p: [i32; 3]) -> bool {
    if tk.k.liq(tk.get(p)).is_none() {
        return false;
    }
    let near = HORIZ.iter().any(|&d| {
        let r = tk.get(add(p, d));
        crate::game::blocks::state::short(&tk.sh.blocks, r) == "blue_ice"
    });
    near && crate::game::blocks::state::of(&tk.sh.blocks, "minecraft:brittle_ice", &[]).is_some_and(|b| tk.set(p, b))
}

/// 隣が変わった: 予約する（溶岩は先に固まるか見る）
pub fn neighbour(tk: &mut Tk, p: [i32; 3], r: u32) {
    let Some(l) = of(tk, r) else { return };
    if l.t == Liq::Lava && harden_lava(tk, p, l, None) {
        return;
    }
    if l.t == Liq::Water && freeze(tk, p) {
        return;
    }
    tk.schedule(p, r, delay(l.t));
}

/// 予約 tick
pub fn scheduled(tk: &mut Tk, p: [i32; 3], r: u32) {
    let Some(l) = of(tk, r) else { return };
    match l.t {
        Liq::Water => {
            // 無限水源: 水源でない水（横へ流れる水・落ちる水のどちらも）が、横の水源 2 つ以上、または横の水源 1 つと
            // 真上の水源に接し、下が固いか水源なら水源になる。
            // minecraft.wiki Water「Source blocks」: "A water source block is created from a flowing block that is horizontally
            // adjacent to two or more other source blocks, and sitting on top of a solid block or another water source block."
            // "A water source block can also be created from a flowing block that is adjacent to one source block horizontally
            // and one vertically above the flowing block."
            // BDS 1.26.70.3 で確かめた（ticket-ops/incident-1588/water/t1）: 海の中のブロックを壊した穴（上から落ちる水・横に水源 4 つ）
            // → 水源。横 1＋上の水源・下は固い → 水源。横 1＋上は落ちる水 → 落ちる水のまま。上の水源だけ（海の床の穴）→ 落ちる水のまま。
            // 横 2・下が空気 → 流れのまま。前は dragonfly のまま深さ 7（横へ流れる水）だけを見ていたので、上から水が落ちてきた穴
            // （海の中で壊したブロックの跡）が落ちる水のまま残った（#1588）。
            if !l.source() {
                let mut count = 0;
                for d in HORIZ {
                    if let Some((nr, _)) = tk.liquid(add(p, d)) {
                        if of(tk, nr).is_some_and(|x| x.t == Liq::Water && x.source()) {
                            count += 1;
                        }
                    }
                }
                if count >= 1 {
                    if let Some((nr, _)) = tk.liquid(add(p, [0, 1, 0])) {
                        if of(tk, nr).is_some_and(|x| x.t == Liq::Water && x.source()) {
                            count += 1;
                        }
                    }
                }
                if count >= 2 && !can_flow_into(tk, l, add(p, [0, -1, 0]), true) {
                    let s = L { t: Liq::Water, depth: 8, falling: false, still: true };
                    set_liquid(tk, p, Some(s));
                    tick_liquid(tk, s, p);
                    return;
                }
            }
            tick_liquid(tk, l, p);
        }
        Liq::Lava => {
            if !harden_lava(tk, p, l, None) {
                tick_liquid(tk, l, p);
            }
        }
    }
}

/// 2 層目の無い昆布・海草の予約 tick: そのマスの水源として流れる（mod.rs の scheduled から）
pub fn wet_plant(tk: &mut Tk, p: [i32; 3]) {
    tick_liquid(tk, L { t: Liq::Water, depth: 8, falling: false, still: true }, p);
}

fn source_around(tk: &mut Tk, b: L, pos: [i32; 3]) -> bool {
    for f in FACES {
        if f[1] == -1 {
            continue;
        }
        let nb = add(pos, f);
        let Some((nr, _)) = tk.liquid(nb) else { continue };
        let Some(side) = of(tk, nr) else { continue };
        if side.t != b.t {
            continue;
        }
        if side_closed(tk, nb, pos) {
            continue;
        }
        if f[1] == 1 || side.source() || side.depth > b.depth {
            return true;
        }
    }
    false
}

fn tick_liquid(tk: &mut Tk, mut b: L, pos: [i32; 3]) {
    if !b.source() && !source_around(tk, b, pos) {
        let res = if b.depth - 4 > 0 { Some(b.with(b.depth - 2 * b.decay(), false)) } else { None };
        set_liquid(tk, pos, res);
        return;
    }
    let here = tk.layers(pos).0;
    let has_displacer = tk.info(here).disp != 0 && tk.k.liq(here).is_none();
    let below = add(pos, [0, -1, 0]);
    let can_below = can_flow_into(tk, b, below, false);
    if b.falling && !can_below {
        b = b.with(8, true);
    } else if can_below && (!has_displacer || !side_closed(tk, pos, below)) {
        flow_into(tk, b.with(8, true), pos, below, true);
    }
    let (depth, decay) = (b.depth, b.decay());
    if depth <= decay {
        return;
    }
    if b.source() || !can_below {
        let paths = paths(tk, b, pos, has_displacer);
        if paths.is_empty() {
            for d in HORIZ {
                let nb = add(pos, d);
                if !has_displacer || !side_closed(tk, pos, nb) {
                    flow_into(tk, b, pos, nb, false);
                }
            }
            return;
        }
        let smallest = paths[0].1;
        for (first, len) in paths {
            if len <= smallest {
                flow_into(tk, b, pos, first, false);
            }
        }
    }
}

/// 低い所への近道（dragonfly の calculateLiquidPaths）。返すのは (最初の一歩, 長さ)。
/// dragonfly は同じ位置を何度も通るが、ここでは (位置, 最初の一歩) ごとに 1 度だけ通る（結果は同じで、探す数が減る）。
fn paths(tk: &mut Tk, b: L, pos: [i32; 3], has_displacer: bool) -> Vec<([i32; 3], usize)> {
    struct Node {
        x: i32,
        z: i32,
        depth: i32,
        len: usize,
        first: usize,
    }
    let decay = b.decay() * 2;
    let mut queue: Vec<Node> = vec![Node { x: pos[0], z: pos[2], depth: b.depth, len: 0, first: usize::MAX }];
    let mut seen: std::collections::HashSet<(i32, i32, usize)> = std::collections::HashSet::new();
    let mut out = vec![];
    let mut shortest = i8::MAX as usize;
    let mut i = 0;
    while i < queue.len() {
        let (nx, nz, nd, nl, nf) = (queue[i].x, queue[i].z, queue[i].depth, queue[i].len, queue[i].first);
        i += 1;
        for (k, d) in [[-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1]].iter().enumerate() {
            let (x, z) = (nx + d[0], nz + d[2]);
            let first = if nf == usize::MAX { k } else { nf };
            let at = [x, pos[1], z];
            if nl == 0 && has_displacer && side_closed(tk, pos, at) {
                continue;
            }
            let node = Node { x, z, depth: nd - decay, len: nl + 1, first };
            // spreadNeighbour
            if node.depth + 3 <= 0 || node.len > shortest {
                continue;
            }
            if !seen.insert((x, z, first)) {
                continue;
            }
            if !can_flow_into(tk, b, at, true) {
                continue;
            }
            if can_flow_into(tk, b, [x, pos[1] - 1, z], false) {
                shortest = node.len;
                let fd = [[-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1]][first];
                out.push((add(pos, fd), node.len));
                continue;
            }
            queue.push(node);
        }
        if queue.len() > 4096 {
            break;
        }
    }
    out
}

/// 流れ込めるか（dragonfly の canFlowInto）
fn can_flow_into(tk: &mut Tk, b: L, pos: [i32; 3], sideways: bool) -> bool {
    let r = tk.get(pos);
    if r == tk.air() {
        return true;
    }
    if r == UNLOADED {
        return false;
    }
    let i = tk.info(r);
    if i.removable > 0 {
        if let Some(l) = of(tk, r) {
            if sideways && (l.source() || l.t != b.t) {
                return false;
            }
        }
        return true;
    }
    if i.disp > 0 {
        return can_displace(i, b.t, b.depth - b.decay(), !sideways);
    }
    melts(tk, b.t, r)
}

/// 溶岩は粉雪のマスへ流れ込む（BDS 1.26.70.3 12/22・bp/Ticknt2day: 粉雪 6 個が全部溶岩に変わった。水は確かめていない）
fn melts(tk: &Tk, t: Liq, r: u32) -> bool {
    t == Liq::Lava && crate::game::blocks::state::short(&tk.sh.blocks, r) == "powder_snow"
}

/// 流れ込む（dragonfly の flowInto）。
fn flow_into(tk: &mut Tk, b: L, src: [i32; 3], pos: [i32; 3], falling: bool) -> bool {
    let new_depth = if falling { b.depth } else { b.depth - b.decay() };
    if new_depth <= 0 && !falling {
        return false;
    }
    let (existing, l1) = tk.layers(pos);
    if existing == UNLOADED {
        return false;
    }
    if let Some(el) = of(tk, existing) {
        if el.t == b.t {
            if el.depth >= new_depth || el.falling {
                return true;
            }
            set_liquid(tk, pos, Some(b.with(new_depth, falling)));
            return true;
        }
        harden(tk, pos, el, src);
        return false;
    }
    // 水を含んだブロックが壊れた直後（水がまだ 2 層目にある 1 tick）: ここへ流れ込むと水源が流れる水に変わり、水がなくなっていた
    // （12/22・bp/Tickfl の水入りのはしご: 2 回に 1 回、420 tick 後に水が 1 つも残らなかった。BDS は水源が残る）
    if existing == tk.air() && tk.k.liq(l1).is_some() {
        return false;
    }
    let i = tk.info(existing);
    if i.disp > 0 && (tk.k.liq(l1).is_some() || tk.always_wet(existing)) {
        return false;
    }
    // 流れる水も入れる物（海のピクルス・トリップワイヤーなど）は、流されずに水を含む（BDS 1.26.70.3）
    let displace = i.disp > 0 && can_displace(i, b.t, new_depth, falling);
    let removable = (i.removable > 0 && !displace) || existing == tk.air() || melts(tk, b.t, existing);
    if !removable && !displace {
        return false;
    }
    if removable && existing != tk.air() {
        tk.set(pos, tk.air());
        match b.t {
            Liq::Water => {
                if i.removable == 2 {
                    tk.drop_of(pos, existing);
                }
            }
            Liq::Lava => tk.sound("fizz", pos),
        }
    }
    set_liquid(tk, pos, Some(b.with(new_depth, falling)));
    true
}

/// 液体を置く・消す（dragonfly の setLiquid）。水を含めるブロックなら 2 層目へ。
pub fn set_liquid(tk: &mut Tk, pos: [i32; 3], b: Option<L>) {
    let (a, l1) = tk.layers(pos);
    if a == UNLOADED {
        return;
    }
    let air = tk.air();
    let Some(b) = b else {
        if tk.k.liq(a).is_some() {
            tk.set_l(pos, 0, air);
        }
        if tk.k.liq(l1).is_some() {
            tk.set_l(pos, 1, air);
        }
        return;
    };
    let i = tk.info(a);
    let replaceable = a == air || tk.k.liq(a).is_some() || i.replaceable || i.removable > 0;
    if !replaceable && !(i.disp > 0 && can_displace(i, b.t, b.depth, b.falling)) {
        return;
    }
    let r = rid(tk, b);
    if a == air || tk.k.liq(a).is_some() {
        if tk.k.liq(l1).is_some() {
            tk.set_l(pos, 1, air);
        }
        tk.set_l(pos, 0, r);
    } else if i.disp > 0 {
        tk.set_l(pos, 1, r);
    } else {
        tk.set_l(pos, 0, r);
    }
}

/// 流れ込まれた液体が固まる（Water.Harden / Lava.Harden の flownIntoBy あり）
fn harden(tk: &mut Tk, pos: [i32; 3], existing: L, src: [i32; 3]) -> bool {
    match existing.t {
        Liq::Water => {
            // 溶岩が上から: 水が石に。横から: 流れてきた溶岩が丸石に
            let up = tk.get(add(pos, [0, 1, 0]));
            if of(tk, up).is_some_and(|l| l.t == Liq::Lava) {
                tk.set(pos, tk.k.stone);
                tk.sound("fizz", pos);
                return true;
            }
            let s = tk.get(src);
            if of(tk, s).is_some_and(|l| l.t == Liq::Lava) {
                tk.set(src, tk.k.cobblestone);
                tk.sound("fizz", pos);
                return true;
            }
            false
        }
        Liq::Lava => {
            let s = tk.get(src);
            if !of(tk, s).is_some_and(|l| l.t == Liq::Water) {
                return false;
            }
            let to = if existing.source() { tk.k.obsidian } else { tk.k.cobblestone };
            tk.set(pos, to);
            tk.sound("fizz", pos);
            true
        }
    }
}

/// 溶岩の周り（下以外）に水があれば黒曜石・丸石、青氷と下にソウルソイルで玄武岩（Lava.Harden の flownIntoBy なし）
fn harden_lava(tk: &mut Tk, pos: [i32; 3], l: L, _by: Option<[i32; 3]>) -> bool {
    let soul_soil = crate::game::blocks::state::short(&tk.sh.blocks, tk.get(add(pos, [0, -1, 0]))) == "soul_soil";
    let mut to = None;
    for f in FACES {
        if f[1] == -1 {
            continue;
        }
        let r = tk.get(add(pos, f));
        if crate::game::blocks::state::short(&tk.sh.blocks, r) == "blue_ice" {
            if soul_soil {
                to = Some(tk.k.basalt);
                break;
            }
            continue;
        }
        // 水を含んだブロックも水（BDS 1.26.70.3 12/22: 水入りのハーフの横の溶岩源は黒曜石になった）
        let wet = tk.liquid(add(pos, f)).is_some_and(|(x, _)| matches!(tk.info(x).k, K::Liquid { t: Liq::Water, .. }));
        if wet {
            to = Some(if l.source() { tk.k.obsidian } else { tk.k.cobblestone });
            break;
        }
    }
    match to {
        Some(b) => {
            tk.sound("fizz", pos);
            tk.set(pos, b);
            true
        }
        None => false,
    }
}

/// バケツで汲める液体（水源で落ちていない）を消して、その種類を返す。
pub fn take_source(tk: &mut Tk, pos: [i32; 3]) -> Option<Liq> {
    let (a, l1) = tk.layers(pos);
    // 泡の柱はマスごと空く
    if tk.info(a).k == K::Bubble {
        super::mark_dried(tk.w.dim, pos);
        tk.set_l(pos, 1, tk.air());
        tk.set(pos, tk.air());
        return Some(Liq::Water);
    }
    if l1 == tk.air() && tk.always_wet(a) {
        return None;
    }
    let (r, _) = tk.liquid(pos)?;
    let l = of(tk, r)?;
    if l.depth != 8 || l.falling {
        return None;
    }
    set_liquid(tk, pos, None);
    Some(l.t)
}

/// バケツから置く（水源。置けたら true）
pub fn place_source(tk: &mut Tk, pos: [i32; 3], t: Liq) -> bool {
    // 置く源は「静かな」ほう（water・lava）。BDS 1.26.70.3: バケツ・ディスペンサーで置くと water／lava の番号が届く
    // （12/10 までは flowing_water／flowing_lava の深さ 0 で置いていた）
    let l = L { t, depth: 8, falling: false, still: true };
    let (a, l1) = tk.layers(pos);
    if a == UNLOADED {
        return false;
    }
    // ネザーでは水は蒸発する（バケツは空になる。音だけ）
    if t == Liq::Water && tk.w.dim == crate::game::dim::NETHER {
        tk.sound("fizz", pos);
        return true;
    }
    let i = tk.info(a);
    let hold = i.disp > 0 && can_displace(i, t, 8, false);
    // もう水を含んでいる物へ水: バケツは空になり、見た目は変わらない（BDS 1.26.70.3・水入りの柵。12/23）
    if hold && tk.k.liq(l1).is_some_and(|l| l.0 == t) {
        return true;
    }
    // 重ねた雪は水を含まず、液体に置き換わる（同）
    let snow = i.k == super::kind::K::Snow && crate::game::blocks::state::get_i(&tk.sh.blocks, a, "height").is_some_and(|h| h < 7);
    let ok = snow || a == tk.air() || tk.k.liq(a).is_some() || i.replaceable || i.removable > 0 || (i.disp > 0 && can_displace(i, t, 8, false) && tk.k.liq(l1).is_none());
    if !ok {
        return false;
    }
    if a != tk.air() && tk.k.liq(a).is_none() && (snow || !hold) {
        // 草などは壊して置く。溶岩は、つる・光る地衣・クモの巣のような「水なら含む物」も置き換える
        // （BDS 1.26.70.3・12/23。前は溶岩だけ消えて、つるが残っていた）
        tk.set(pos, tk.air());
        if i.removable == 2 {
            tk.drop_of(pos, a);
        }
    }
    set_liquid(tk, pos, Some(l));
    true
}
