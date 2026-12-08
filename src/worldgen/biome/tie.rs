//! バイオームの「近さが同じ」ときの選び方を Java の Climate.RTree に合わせる。
//!
//! Java は 7 次元（温度・湿度・大陸性・浸食・深さ・奇妙さ・offset）の R 木で一番近い葉を探す。
//! 近さが同じ葉が 2 つ以上あると、
//! - 前の検索の結果（lastResult。スレッドごと）が同じ近さなら、それを返す。
//! - そうでなければ、木を深さ優先でたどって最初に出会う葉を返す。
//!
//! なので、
//! - 木の葉の並び（rank）を Java の build と同じ手順で作る。
//! - 同点のときだけ「前の結果 → rank の小さい葉」で選ぶ。
//!
//! 前の結果は、チャンクのバイオームを埋める順（LevelChunkSection.fillBiomesFromNoise: 区画ごとに x, y, z）でたどる。

use super::{BiomeList, Entry};

/// 同点の印（column_leaves の結果の上位ビット）
pub const TIE: u32 = 1 << 31;

const CHILDREN_PER_NODE: usize = 19;

type Space = [(i64, i64); 7];

enum Node {
    Leaf(u32, Space),
    Sub(Vec<Node>, Space),
}

impl Node {
    fn space(&self) -> &Space {
        match self {
            Node::Leaf(_, s) | Node::Sub(_, s) => s,
        }
    }
}

fn space_of(e: &Entry) -> Space {
    [e.r[0], e.r[1], e.r[2], e.r[3], e.r[4], e.r[5], (e.offset, e.offset)]
}

fn span(children: &[Node]) -> Space {
    span_of(children.iter())
}

fn span_of<'a>(mut it: impl Iterator<Item = &'a Node>) -> Space {
    let mut b = *it.next().unwrap().space();
    for c in it {
        let s = c.space();
        for d in 0..7 {
            b[d] = (b[d].0.min(s[d].0), b[d].1.max(s[d].1));
        }
    }
    b
}

fn center(n: &Node, d: usize) -> i64 {
    let p = n.space()[d];
    (p.0 + p.1) / 2
}

/// Climate.RTree.sort の比べ方: dimension から順に 7 次元の中心で比べる（absolute なら絶対値）
fn cmp(a: &Node, b: &Node, dim: usize, absolute: bool) -> std::cmp::Ordering {
    for k in 0..7 {
        let d = (dim + k) % 7;
        let (x, y) = (center(a, d), center(b, d));
        let (x, y) = if absolute { (x.abs(), y.abs()) } else { (x, y) };
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => continue,
            o => return o,
        }
    }
    std::cmp::Ordering::Equal
}

/// 安定な並べ替え（Java の List.sort と同じ）
fn sort(nodes: &mut [Node], dim: usize, absolute: bool) {
    nodes.sort_by(|a, b| cmp(a, b, dim, absolute));
}

fn bucketize(nodes: Vec<Node>) -> Vec<Node> {
    let expected = (CHILDREN_PER_NODE as f64).powf(((nodes.len() as f64 - 0.01).ln() / (CHILDREN_PER_NODE as f64).ln()).floor()) as i32 as usize;
    let mut buckets = vec![];
    let mut cur: Vec<Node> = vec![];
    for n in nodes {
        cur.push(n);
        if cur.len() >= expected {
            let s = span(&cur);
            buckets.push(Node::Sub(std::mem::take(&mut cur), s));
        }
    }
    if !cur.is_empty() {
        let s = span(&cur);
        buckets.push(Node::Sub(cur, s));
    }
    buckets
}

fn cost(s: &Space) -> i64 {
    s.iter().map(|p| (p.1 - p.0).abs()).sum()
}

fn build(mut children: Vec<Node>) -> Node {
    if children.len() == 1 {
        return children.pop().unwrap();
    }
    if children.len() <= CHILDREN_PER_NODE {
        children.sort_by_key(|n| n.space().iter().map(|p| ((p.0 + p.1) / 2).abs()).sum::<i64>());
        let s = span(&children);
        return Node::Sub(children, s);
    }
    // Java は同じ並びを d = 0..7 で順に並べ替えていき、費用が一番小さかった時の並びを使う
    let n = children.len();
    let expected = (CHILDREN_PER_NODE as f64).powf(((n as f64 - 0.01).ln() / (CHILDREN_PER_NODE as f64).ln()).floor()) as i32 as usize;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut min_cost = i64::MAX;
    let mut min_dim = 0;
    let mut min_idx = idx.clone();
    for d in 0..7 {
        idx.sort_by(|&a, &b| cmp(&children[a], &children[b], d, false));
        let total: i64 = idx.chunks(expected).map(|c| cost(&span_of(c.iter().map(|&i| &children[i])))).sum();
        if min_cost > total {
            min_cost = total;
            min_dim = d;
            min_idx = idx.clone();
        }
    }
    let mut slots: Vec<Option<Node>> = children.into_iter().map(Some).collect();
    let children: Vec<Node> = min_idx.iter().map(|&i| slots[i].take().unwrap()).collect();
    let mut buckets = bucketize(children);
    sort(&mut buckets, min_dim, true);
    let subs = buckets
        .into_iter()
        .map(|b| match b {
            Node::Sub(c, _) => build(c),
            l => l,
        })
        .collect::<Vec<_>>();
    let s = span(&subs);
    Node::Sub(subs, s)
}

fn walk(n: &Node, rank: &mut [u32], next: &mut u32) {
    match n {
        Node::Leaf(i, _) => {
            rank[*i as usize] = *next;
            *next += 1;
        }
        Node::Sub(c, _) => c.iter().for_each(|c| walk(c, rank, next)),
    }
}

/// 各項目の、Java の R 木を深さ優先でたどったときの順番
pub fn leaf_rank(entries: &[Entry]) -> Vec<u32> {
    if entries.is_empty() {
        return vec![];
    }
    let leaves = entries.iter().enumerate().map(|(i, e)| Node::Leaf(i as u32, space_of(e))).collect();
    let root = build(leaves);
    let mut rank = vec![0; entries.len()];
    walk(&root, &mut rank, &mut 0);
    rank
}

#[inline]
fn d2(r: (i64, i64), v: i64) -> i64 {
    let x = super::dist(r, v);
    x * x
}

impl BiomeList {
    /// column と同じ。ただし結果は項目の番号で、同点のときは TIE を立てる
    pub fn column_leaves(&self, climate: [i64; 5], depths: &[i64], out: &mut Vec<u32>, scratch: &mut Vec<(i64, u32, u32)>) {
        let groups = &self.depth_groups;
        scratch.clear();
        scratch.resize(groups.len(), (i64::MAX, 0, 0));
        for (i, e) in self.entries.iter().enumerate() {
            let part = d2(e.r[0], climate[0]) + d2(e.r[1], climate[1]) + d2(e.r[2], climate[2]) + d2(e.r[3], climate[3]) + d2(e.r[5], climate[4]) + e.offset * e.offset;
            let g = &mut scratch[self.group_of[i] as usize];
            if part < g.0 {
                *g = (part, i as u32, 1);
            } else if part == g.0 {
                g.2 += 1;
            }
        }
        out.clear();
        for &d in depths {
            let mut best = i64::MAX;
            let mut bi = u32::MAX;
            let mut n = 0;
            for (g, &(part, i, c)) in scratch.iter().enumerate() {
                if part == i64::MAX {
                    continue;
                }
                let t = part + d2(groups[g], d);
                if t < best {
                    best = t;
                    bi = i;
                    n = c;
                } else if t == best {
                    n += c;
                    bi = bi.min(i);
                }
            }
            out.push(if n > 1 { bi | TIE } else { bi });
        }
    }

    /// 同点の所で Java が返す項目: 前の結果が同じ近さならそれ、でなければ木の順の早いもの
    pub fn resolve_tie(&self, climate: [i64; 5], depth: i64, last: Option<u32>) -> u32 {
        let dist = |e: &Entry| d2(e.r[0], climate[0]) + d2(e.r[1], climate[1]) + d2(e.r[2], climate[2]) + d2(e.r[3], climate[3]) + d2(e.r[4], depth) + d2(e.r[5], climate[4]) + e.offset * e.offset;
        let best = self.entries.iter().map(dist).min().unwrap();
        if let Some(l) = last {
            if dist(&self.entries[l as usize]) == best {
                return l;
            }
        }
        let rank = self.rank.get_or_init(|| leaf_rank(&self.entries));
        (0..self.entries.len() as u32).filter(|&i| dist(&self.entries[i as usize]) == best).min_by_key(|&i| rank[i as usize]).unwrap()
    }
}
