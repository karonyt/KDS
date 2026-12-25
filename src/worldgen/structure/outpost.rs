//! 前哨基地の塔のまわりの建物（檻・テント・丸太・的）を統合版の置き方で（12/25 #1560）。
//!
//! Java はまわりの板（feature_plate）のつなぎ目 15 個ずつに建物をつなぐので、1 つの基地に 0〜13 個できる。統合版は型も置き方も別で、
//! 塔のまわりの 4 つの隅に 1 つずつ、多くても 4 つ。BDS 1.26.70.3 に種 12345 の 81 か所を作らせ、ブロックとチャンクの記録 0x77
//! （部品の箱）を読んで決めた（bp/KaroOp1・KaroOp2。隅は 298 個）:
//! - 隅ごとに必ず 1 つ選ぶ。種類は 7 つから同じ割合、向きは 4 つ。
//! - 位置: 箱の小さい角が、塔の箱（16×16）の小さい角から −19〜−5 か +13〜+27（x・z それぞれ）。
//! - 箱は型より 1 マス大きく、型は箱の中の角（向きで決まる）から回す。
//! - 高さ: 箱の真ん中の柱の地面のすぐ上（置かれた 239 個の全部）。地面はならさない。
//! - 置かない: 真ん中が水・四隅の 2 つ以上が水・四隅の高さの差が 8 以上（238＋21 個のうち 7 個だけ合わない。その 5 個は平らな所で、訳は不明）。
//!   置かなかった物も箱は残り（y 63〜319 のまま）、略奪者はそこにも湧く（bp/KaroOp3）。

use super::jigsaw::JPiece;
use super::*;

/// 置かなかった建物の箱の高さ
const LEFT: (i32, i32) = (63, 319);

pub struct Feature {
    core: Core,
    /// None = 置かなかった物
    body: Option<JPiece>,
    /// 型の下に敷くダークオークの板（統合版の型にはあり、Java の型には無い）
    floor: Vec<[i32; 3]>,
    plank: u16,
}

/// 型の名前 → (Java の型の中での統合版の型の角 x・z, 統合版の型の大きさ, 床の板の範囲 x0 x1 z0 z1)
fn shape(name: &str) -> Option<([i32; 2], [i32; 3], Option<[i32; 4]>)> {
    Some(match name.rsplit('/').next()? {
        "feature_cage1" | "feature_cage2" => ([1, 1], [6, 5, 6], Some([1, 4, 1, 4])),
        "feature_cage_with_allays" => ([0, 0], [7, 4, 7], None),
        "feature_tent1" | "feature_tent2" => ([0, 0], [6, 5, 7], Some([1, 4, 1, 5])),
        "feature_logs" => ([0, 0], [6, 3, 7], None),
        "feature_targets" => ([0, 0], [3, 3, 7], None),
        _ => return None,
    })
}

/// 四隅の高さと水から、置くか。h = (水の面も含む高さ, 水の底の高さ)
fn fits(mid: (i32, i32), corners: [(i32, i32); 4]) -> bool {
    let wet = |h: (i32, i32)| h.0 != h.1;
    let (lo, hi) = corners.iter().fold((i32::MAX, i32::MIN), |a, h| (a.0.min(h.1), a.1.max(h.1)));
    !wet(mid) && corners.iter().filter(|h| wet(**h)).count() < 2 && hi - lo <= 7
}

/// tower = 塔の箱（16×16）の小さい角 [x, z]。make = 型の番号・位置・向きから部品を作る。height = (x, z) の (地面の上の高さ, 水の底の高さ)
pub fn features(r: &mut Legacy, tower: [i32; 2], names: &[String], plank: u16, make: &dyn Fn(usize, [i32; 3], u8) -> JPiece, height: &dyn Fn(i32, i32) -> (i32, i32)) -> Vec<Feature> {
    let mut out = vec![];
    if names.is_empty() {
        return out;
    }
    for (east, south) in [(false, false), (false, true), (true, false), (true, true)] {
        let k = r.next_int(names.len() as i32) as usize;
        let rot = r.next_int(4) as u8;
        let dx = r.next_int(15) + if east { 13 } else { -19 };
        let dz = r.next_int(15) + if south { 13 } else { -19 };
        let Some((d, size, floor)) = shape(&names[k]) else { continue };
        let (w, l) = if rot & 1 == 1 { (size[2], size[0]) } else { (size[0], size[2]) };
        let (x0, z0) = (tower[0] + dx, tower[1] + dz);
        let (x1, z1) = (x0 + w, z0 + l);
        let mid = height(x0 + (w + 1) / 2, z0 + (l + 1) / 2);
        // 四隅は型の角
        let c = [height(x0, z0), height(x1 - 1, z0), height(x0, z1 - 1), height(x1 - 1, z1 - 1)];
        if !fits(mid, c) {
            out.push(Feature { core: Core::new(BB::new(x0, LEFT.0, z0, x1, LEFT.1, z1), None, 0), body: None, floor: vec![], plank });
            continue;
        }
        let y = mid.0;
        let turn = |p: [i32; 3]| crate::worldgen::template::rotate_pos(p, rot);
        let o = [if matches!(rot, 1 | 2) { x1 } else { x0 }, y, if matches!(rot, 2 | 3) { z1 } else { z0 }];
        let add = |a: [i32; 3], b: [i32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let at = add(o, turn([-d[0], floor.is_some() as i32, -d[1]]));
        let planks = floor.map_or(vec![], |f| (f[0]..=f[1]).flat_map(|x| (f[2]..=f[3]).map(move |z| [x, 0, z])).map(|p| add(o, turn(p))).collect());
        out.push(Feature { core: Core::new(BB::new(x0, y, z0, x1, y + size[1], z1), None, 0), body: Some(make(k, at, rot)), floor: planks, plank });
    }
    out
}

impl Piece for Feature {
    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }
    fn place(&self, p: &mut Put, r: &mut Wg, reference: [i32; 3]) {
        let Some(b) = &self.body else { return };
        for f in &self.floor {
            if p.chunk.inside(f[0], f[1], f[2]) {
                p.lv.set(f[0], f[1], f[2], self.plank);
            }
        }
        b.place(p, r, reference);
    }
    /// 統合版はまわりの地面をならさない
    fn rigid_ground_delta(&self) -> Option<i32> {
        None
    }
    fn label(&self) -> String {
        self.body.as_ref().map_or("outpost:left".into(), |b| b.label())
    }
}

/// 略奪者の湧く列（x, z, 下の y, 上の y）。塔の箱と、建物の箱（置かなかった物も）を、チャンクで切った箱ごとに 1 列。
/// 真ん中は端の合計が奇数なら大きい方（BDS 1.26.70.3 12/25 bp/KaroOp3）。高さは
/// - 塔: 箱のいちばん上のマスを除く（最上階の床に湧き、屋根の上には湧かない）。1 番目の部品（base_plate）の箱が塔の 16×16 で、高さは塔の型（watchtower）から
/// - 置いた建物: 箱の下から +1 だけ（檻・テントの床の上。湧いた 13 列の全部。テントの斜めの屋根・丸太の上では一度も湧かない: bp/KaroOp4・KaroOp6）
/// - 置かなかった建物: 箱の中（地面の上に湧く）
pub fn spots(pieces: &[Box<dyn Piece>], cx: i32, cz: i32) -> Vec<[i32; 4]> {
    let mut out = vec![];
    let ty = pieces.iter().find(|p| p.label().contains("watchtower")).map(|p| p.core().bb.y0);
    for (i, p) in pieces.iter().enumerate() {
        let l = p.label();
        let mut b = p.core().bb;
        if i == 0 {
            let Some(y) = ty else { continue };
            (b.y0, b.y1) = (y, y + 21);
        } else if l.contains("watchtower") {
            continue;
        }
        let (x0, x1, z0, z1) = (b.x0.max(cx * 16), b.x1.min(cx * 16 + 15), b.z0.max(cz * 16), b.z1.min(cz * 16 + 15));
        if x0 > x1 || z0 > z1 {
            continue;
        }
        let (y0, y1) = if i == 0 || l == "outpost:left" { (b.y0, b.y1 - 1) } else { (b.y0 + 1, b.y0 + 1) };
        let s = [(x0 + x1 + 1) >> 1, (z0 + z1 + 1) >> 1, y0, y1];
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_not_built() {
        let g = |y: i32| (y, y);
        assert!(fits(g(70), [g(70), g(66), g(73), g(70)]));
        assert!(!fits(g(70), [g(70), g(66), g(74), g(70)]));
        assert!(!fits((63, 60), [g(63); 4]));
        assert!(fits(g(64), [g(64), (63, 61), g(64), g(65)]));
        assert!(!fits(g(64), [g(64), (63, 61), (63, 61), g(65)]));
    }

    /// 種 12345 の 12 か所: 塔のほかは隅に 1 つずつの 4 つで、塔の列は 1・2・4 本のどれか（本家の向きごとの数と同じ）
    #[test]
    fn four_corners_and_columns() {
        let ow = crate::worldgen::Overworld::new(12345);
        let (mut built, mut n) = (0, 0);
        for (cx, cz) in [(34, 8), (122, 130), (187, 26), (108, 171), (210, -46), (-51, -211), (-222, 16), (-73, -277), (194, 248), (-352, 22), (89, 344), (-213, -305)] {
            for s in ow.structures.starts_in_chunk_of(&ow.dim, cx, cz, &|k| k.ends_with("pillager_outpost")) {
                n += 1;
                let t = s.pieces[0].core().bb;
                assert_eq!((t.x1 - t.x0, t.z1 - t.z0), (15, 15));
                assert_eq!(s.pieces.len(), 6);
                let mut q = vec![];
                for p in &s.pieces[2..] {
                    let b = p.core().bb;
                    let (dx, dz) = (b.x0 - t.x0, b.z0 - t.z0);
                    assert!([dx, dz].iter().all(|d| (-19..=-5).contains(d) || (13..=27).contains(d)), "{dx} {dz}");
                    q.push((dx > 0, dz > 0));
                    built += (p.label() != "outpost:left") as i32;
                }
                q.sort();
                q.dedup();
                assert_eq!(q.len(), 4);
                let (c0, c1) = (s.chunk.0 - 3, s.chunk.1 - 3);
                let all: Vec<_> = (0..49).flat_map(|i| spots(&s.pieces, c0 + i % 7, c1 + i / 7)).collect();
                // 置いた建物の列は床の上だけ
                for p in s.pieces[2..].iter().filter(|p| p.label() != "outpost:left") {
                    let b = p.core().bb;
                    assert!(all.iter().any(|q| q[0] >= b.x0 && q[0] <= b.x1 && q[1] >= b.z0 && q[1] <= b.z1 && q[2] == b.y0 + 1 && q[3] == q[2]), "{b:?} {all:?}");
                }
                let tower: Vec<_> = all.iter().filter(|p| p[0] >= t.x0 && p[0] <= t.x1 && p[1] >= t.z0 && p[1] <= t.z1 && p[3] - p[2] == 20).collect();
                assert!(matches!(tower.len(), 1 | 2 | 4), "{tower:?}");
                // どの列も、チャンクの角から 0 か 8
                assert!(tower.iter().all(|p| p[0].rem_euclid(8) == 0 && p[1].rem_euclid(8) == 0), "{tower:?}");
            }
        }
        assert!(n >= 10 && built * 10 >= n * 4 * 6, "{n} {built}");
    }
}
