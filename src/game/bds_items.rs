//! BDS 1.26.70.3 で測った「スクリプトから見えるバニラのアイテムの性質」（data/vanilla/1.26.66/bds_item_script.json）。
//! 作り方: tools/use-cmp/item-probe（ItemProbe パックを BDS に入れて出した値を gen.py で表にする）。
//! 1 件 = [最大耐久(-1 なし), エンチャント可, 染められる, 食べ物の部品, クールダウン [組, tick] か 0, タグ, 重さ, 堆肥の確率(-1 なし), 付くエンチャント]
//! 鯖移動（PlayerDB）で BDS の鯖と同じ物を同じ形で書き出す・読み込むために、バニラの物はこの表どおりに答える。

use std::collections::HashMap;
use std::sync::OnceLock;

const SRC: &str = include_str!("../../data/vanilla/1.26.66/bds_item_script.json");

fn table() -> &'static HashMap<String, serde_json::Value> {
    static T: OnceLock<HashMap<String, serde_json::Value>> = OnceLock::new();
    T.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(SRC).unwrap_or_default();
        v["items"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
    })
}

/// その名前の行（JSON の文字。表に無い物 = アドオンの物・BDS が ItemTypes に出さない物は None）
pub fn row_json(name: &str) -> Option<String> {
    table().get(name).map(|v| v.to_string())
}

/// その物に BDS のタグが付いているか（表に無い物は None）
pub fn has_tag(name: &str, tag: &str) -> Option<bool> {
    Some(table().get(name)?[5].as_array()?.iter().any(|x| x.as_str() == Some(tag)))
}

/// 最大耐久（BDS のスクリプトの maxDurability）。`ItemInfo::durability` は「減りがこの数になったら壊れる」数で 1 多い物があるので、
/// 金床・砥石・作業台の修理はこちらで計算する。バニラの物でない・耐久の無い物は None
pub fn max_durability(name: &str) -> Option<i32> {
    table().get(name)?[0].as_i64().filter(|&d| d > 0).map(|d| d as i32)
}

/// 堆肥の確率（0〜1。表にあって堆肥にならない物は Some(None)、表に無い物は None）
pub fn compost(name: &str) -> Option<Option<f32>> {
    let r = table().get(name)?;
    let c = r[7].as_f64().unwrap_or(-1.0);
    Some((c >= 0.0).then_some(c as f32 / 100.0))
}

/// ポーションの種類の表 [[名前, 効果の長さ(tick)], …]（データ値の順）
pub fn potions_json() -> String {
    let v: serde_json::Value = serde_json::from_str(SRC).unwrap_or_default();
    v["potions"].to_string()
}
