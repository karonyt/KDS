//! 行動パックのブロックの、置くとき・まわりが変わったときに見るもの（addon_blocks.rs が読む）。
//! - placement_filter: conditions のどれかに合う面・ブロックにだけ置ける。まわりが変わって合わなくなったら壊れる（BDS と同じ）。
//!   allowed_faces は「どの面に付けて置いたか」（up = 下のブロックの上面）。block_filter は名前か tags（q.any_tag / q.all_tags）。
//!   tags は独自ブロックならその tag:*、バニラのブロックなら BDS から書き出した表（data/vanilla/1.26.66/block_tags.txt）。
//! - placement_direction の y_rotation_offset（90 度ごと）
//!
//! 起動時に set で入れ、毎回は名前で 1 回引くだけ。

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq)]
pub enum BF {
    Name(String),
    /// (すべてか, タグ)
    Tags(bool, Vec<String>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BlockX {
    /// (面の印 下1 上2 北4 南8 西16 東32, 合うブロック。空なら何でも)
    pub filter: Vec<(u8, Vec<BF>)>,
    /// y_rotation_offset（90 度の数）
    pub y_quarters: u8,
    pub tags: Vec<String>,
    /// redstone_conductivity の redstone_conductor（書いてあるときだけ。古い版は BDS が足すものも）
    pub conductor: Option<bool>,
    /// minecraft:friction（0〜0.9、ふつう 0.4）
    pub friction: Option<f32>,
    /// minecraft:movable の movement_type（ピストン）: None = push_pull（ふつう）・Push = 押せるが引けない・Immovable・Popped = 押すと壊れる
    pub movement: Option<Movement>,
    /// minecraft:map_color（地図の色。"#rrggbb"・{"color": …}・[r, g, b]）
    pub map_color: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    Push,
    Immovable,
    Popped,
}

/// minecraft:map_color の値 → RGB
pub fn map_color_of(v: &serde_json::Value) -> Option<[u8; 3]> {
    match v {
        serde_json::Value::String(s) => {
            let h = s.trim_start_matches('#');
            let n = u32::from_str_radix(h.get(..6)?, 16).ok()?;
            Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
        }
        serde_json::Value::Array(a) if a.len() >= 3 => {
            let c = |i: usize| a[i].as_f64().map(|x| if x <= 1.0 && a.iter().all(|y| y.as_f64().is_some_and(|y| y <= 1.0)) { (x * 255.0).round() as u8 } else { x as u8 });
            Some([c(0)?, c(1)?, c(2)?])
        }
        serde_json::Value::Object(o) => map_color_of(o.get("color")?),
        _ => None,
    }
}

pub fn movement_of(v: &serde_json::Value) -> Option<Movement> {
    match v["movement_type"].as_str()? {
        "push" => Some(Movement::Push),
        "immovable" => Some(Movement::Immovable),
        "popped" => Some(Movement::Popped),
        _ => None,
    }
}

impl BlockX {
    pub fn is_empty(&self) -> bool {
        self.filter.is_empty() && self.y_quarters == 0 && self.conductor.is_none() && self.friction.is_none() && self.movement.is_none() && self.map_color.is_none()
    }
}

pub fn full(n: &str) -> String {
    if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") }
}

/// "q.any_tag('a', 'b')" → (false, [a, b])
pub fn tags_expr(s: &str) -> BF {
    let all = s.contains("all_tags");
    let mut out = vec![];
    let mut rest = s;
    while let Some(i) = rest.find('\'') {
        let r = &rest[i + 1..];
        let Some(j) = r.find('\'') else { break };
        out.push(r[..j].to_string());
        rest = &r[j + 1..];
    }
    BF::Tags(all, out)
}

pub fn parse_filter(v: &serde_json::Value) -> Vec<(u8, Vec<BF>)> {
    v["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let mut faces = 0u8;
            let list: Vec<&str> = c["allowed_faces"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
            for fc in &list {
                faces |= match *fc {
                    "down" => 1,
                    "up" => 2,
                    "north" => 4,
                    "south" => 8,
                    "west" => 16,
                    "east" => 32,
                    "side" => 4 | 8 | 16 | 32,
                    "all" => 63,
                    _ => 0,
                };
            }
            if list.is_empty() {
                faces = 63;
            }
            let bf = c["block_filter"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| match x {
                    serde_json::Value::String(n) => Some(BF::Name(full(n))),
                    _ => x["name"].as_str().map(|n| BF::Name(full(n))).or_else(|| x["tags"].as_str().map(tags_expr)),
                })
                .collect();
            (faces, bf)
        })
        .collect()
}

static BLOCKS: OnceLock<HashMap<String, BlockX>> = OnceLock::new();

pub fn set(m: HashMap<String, BlockX>) {
    let _ = BLOCKS.set(m);
}

pub fn get(name: &str) -> Option<&'static BlockX> {
    BLOCKS.get()?.get(name)
}

/// バニラのブロックのタグ（"minecraft:" を除いた名前 → タグ。BDS 1.26.66 の BlockPermutation.getTags()）
fn vanilla_tags() -> &'static HashMap<&'static str, Vec<&'static str>> {
    static T: OnceLock<HashMap<&'static str, Vec<&'static str>>> = OnceLock::new();
    T.get_or_init(|| {
        include_str!("../../../data/vanilla/1.26.66/block_tags.txt")
            .lines()
            .filter_map(|l| {
                let (n, t) = l.split_once(' ')?;
                Some((n, t.split(',').collect()))
            })
            .collect()
    })
}

/// バニラのブロック（"minecraft:" なしの名前）のタグ。並びは BDS の getTags のまま
pub fn vanilla_tags_of(n: &str) -> &'static [&'static str] {
    vanilla_tags().get(n).map(|v| v.as_slice()).unwrap_or(&[])
}

/// ブロック（"minecraft:" つきでもなしでも）がタグを持つか
pub fn has_tag(name: &str, tag: &str) -> bool {
    if let Some(n) = name.strip_prefix("minecraft:").or_else(|| (!name.contains(':')).then_some(name)) {
        return vanilla_tags().get(n).is_some_and(|t| t.contains(&tag));
    }
    get(name).is_some_and(|b| b.tags.iter().any(|x| x == tag))
}

/// block_filter・digger の 1 つに合うか
pub fn matches(f: &BF, full_name: &str) -> bool {
    match f {
        BF::Name(n) => n == full_name,
        BF::Tags(true, t) => !t.is_empty() && t.iter().all(|x| has_tag(full_name, x)),
        BF::Tags(false, t) => t.iter().any(|x| has_tag(full_name, x)),
    }
}

/// ブロックの滑り（Java の slipperiness = 1 − 統合版の friction）。ふつう（0.6）なら None。
/// バニラの氷・スライムと、行動パックの minecraft:friction。最初に呼んだときに状態の番号の表を作る
pub fn slip(blocks: &crate::data::Blocks, rid: u32) -> Option<f32> {
    static T: OnceLock<HashMap<u32, f32>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m = HashMap::new();
        for s in &blocks.states {
            // 統合版の friction（BDS の値）: 氷 0.02・青氷 0.011・スライム 0.2・ふつう 0.4
            let fr = match s.name.as_str() {
                "minecraft:ice" | "minecraft:packed_ice" | "minecraft:frosted_ice" => Some(0.02),
                "minecraft:blue_ice" => Some(0.011),
                "minecraft:slime" => Some(0.2),
                n => get(n).and_then(|x| x.friction),
            };
            if let Some(f) = fr.filter(|f| (f - 0.4f32).abs() > 1e-4) {
                m.insert(s.network_hash, (1.0 - f).clamp(0.0, 0.999));
            }
        }
        m
    });
    t.get(&rid).copied()
}

/// 置いた面 face（支えは反対側）に、名前 support のブロックがあるとき置けるか
pub fn fits(x: &BlockX, face: u8, support: &str) -> bool {
    if x.filter.is_empty() {
        return true;
    }
    let sup = full(support);
    x.filter.iter().any(|(mask, bf)| mask & (1 << face) != 0 && (bf.is_empty() || bf.iter().any(|f| matches(f, &sup))))
}

/// まわりが変わったとき: どれかの面の支えで合えば残る（support(f) は面 f に付けたときの支えの名前）
pub fn stays(x: &BlockX, support: impl Fn(u8) -> String) -> bool {
    x.filter.is_empty() || (0..6u8).any(|f| x.filter.iter().any(|(m, _)| m & (1 << f) != 0) && fits(x, f, &support(f)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter() {
        let j: serde_json::Value = serde_json::from_str(
            r#"{"conditions":[{"allowed_faces":["up"],"block_filter":["dirt",{"name":"minecraft:grass_block"},{"tags":"q.any_tag('stone')"}]}]}"#,
        )
        .unwrap();
        let x = BlockX { filter: parse_filter(&j), ..Default::default() };
        assert!(fits(&x, 1, "minecraft:dirt"));
        assert!(fits(&x, 1, "grass_block"));
        assert!(!fits(&x, 2, "minecraft:dirt"));
        assert!(fits(&x, 1, "minecraft:cobblestone"), "cobblestone は stone タグ");
        assert!(!fits(&x, 1, "minecraft:sand"));
        assert!(has_tag("minecraft:stone", "minecraft:is_pickaxe_item_destructible"));
        assert!(has_tag("oak_log", "minecraft:is_axe_item_destructible"));
        assert!(!has_tag("minecraft:dirt", "minecraft:is_pickaxe_item_destructible"));
        assert_eq!(x.filter[0].1[2], BF::Tags(false, vec!["stone".into()]));
    }
}
