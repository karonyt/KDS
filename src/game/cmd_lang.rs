//! コマンドの返事に入れる英語の名前（BDS は en_US の名前を文字で返す: "Cow"・"Diamond Sword"。12/8 BDS 1.26.66 で確かめた）。
//! 表は data/java/26.3/bedrock_lang.tsv.gz（統合版の en_US.lang のうち Java に無いキー。entity.*.name・item.*.name・tile.*.name はほぼ入っている）。
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

fn table() -> &'static HashMap<String, String> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        let mut s = String::new();
        if flate2::read::GzDecoder::new(&include_bytes!("../../data/java/26.3/bedrock_lang.tsv.gz")[..]).read_to_string(&mut s).is_ok() {
            for line in s.lines() {
                let mut it = line.splitn(3, '\t');
                let (Some(k), Some(en)) = (it.next(), it.next()) else { continue };
                if (k.starts_with("entity.") || k.starts_with("item.") || k.starts_with("tile.")) && k.ends_with(".name") {
                    m.insert(k.to_string(), en.to_string());
                }
            }
        }
        m
    })
}

/// 翻訳キーの英語（無ければ None）
pub fn en(key: &str) -> Option<&'static str> {
    table().get(key).map(|s| s.as_str())
}

/// 文の中の「%entity.xxx.name」を英語に直す（表に無いものはそのまま）
pub fn resolve_entity_keys(s: &str) -> String {
    if !s.contains("%entity.") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("%entity.") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find(".name") {
            Some(j) => {
                let key = &tail[..j + 5];
                match en(key) {
                    Some(v) if !key[7..j].contains([' ', ',']) => out.push_str(v),
                    // 英語の無いもの（アドオンのモブなど）: BDS 1.26.70.3 は % を外したキーのまま返す（12/12 kill・damage で確かめた）
                    _ => out.push_str(key),
                }
                rest = &tail[j + 5..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// ブロックの名前キー（BDS の testforblock の返事は "%tile.stone.stone.name" の形。12/8 撮った）。
/// 表は data/vanilla/1.26.66/item_lockeys.json。無いものは tile.<名前>.name。
pub fn tile_key(name: &str) -> String {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    let t = T.get_or_init(|| serde_json::from_str(include_str!("../../data/vanilla/1.26.66/item_lockeys.json")).unwrap_or_default());
    let full = if name.contains(':') { name.to_string() } else { format!("minecraft:{name}") };
    match t.get(&full) {
        Some(k) if k.starts_with("tile.") => format!("%{k}"),
        _ => format!("%tile.{}.name", full.trim_start_matches("minecraft:")),
    }
}
