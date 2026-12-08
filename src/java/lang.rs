//! 統合版の翻訳キーを Java の人へ（Java に無いキーはサーバーで文字に直す）。
//! - Java にも同じキーがあるもの（multiplayer.player.joined・death.attack.mob など）は translate のまま（その人の言語で出る）。
//! - 統合版だけにあるもの（entity.zombie.name・death.attack.sweetBerry・commands.* など）は
//!   data/java/26.3/bedrock_lang.tsv.gz（tools/java-lang.py。BDS の en_US.lang・ja_JP.lang から Java に無いキーだけ）で文字にする。
//! - アドオンの独自キーは、配っているリソースパック（world_resource_packs.json）の texts/en_US.lang・ja_JP.lang（上のパックほど優先）。
//! - 言語: その人の言語設定（CLIENT_INFORMATION の locale）が ja なら日本語、ほかは英語（日本語が無いキーも英語）。
//! - 引数が "%entity.zombie.name" のようにキーなら、それも直す（1 段だけ）。
use super::codec::Nbt;
use crate::game::session::Shared;
use std::cell::Cell;
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

#[derive(Default)]
struct Table {
    en: HashMap<String, String>,
    ja: HashMap<String, String>,
}

static TABLE: OnceLock<Table> = OnceLock::new();

thread_local! {
    static JA: Cell<bool> = const { Cell::new(false) };
}

/// 統合版の lang の ~LINEBREAK~ は、統合版のクライアントが改行に変える。Java には無いので、ここで改行にする（12/8 実機: そのまま出ていた）
fn linebreak(v: &str) -> String {
    v.replace("~LINEBREAK~", "\n")
}

fn parse_lang(text: &str, into: &mut HashMap<String, String>) {
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').trim_end_matches('\r');
        if line.is_empty() || line.starts_with("##") {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.split("\t#").next().unwrap_or("").trim_end();
        into.entry(k.trim().to_string()).or_insert_with(|| linebreak(v));
    }
}

fn load(shared: &Shared) -> Table {
    let mut t = Table::default();
    // アドオン（先に入れたものが勝つ。上のパックほど優先）
    for p in &shared.packs.list {
        use std::os::unix::fs::FileExt;
        let mut buf = vec![0u8; p.size as usize];
        if p.file.read_exact_at(&mut buf, 0).is_err() {
            continue;
        }
        // 前は read_zip（manifest.json だけ出す）を使っていて、アドオンのキーが 0 件だった（12/7 実機: チャットのキーがそのまま）
        let Some(files) = crate::game::packs::read_zip_where(&buf, |n| n.ends_with(".lang")) else { continue };
        for (name, body) in files {
            let Ok(text) = std::str::from_utf8(&body) else { continue };
            if name.ends_with("texts/en_US.lang") {
                parse_lang(text, &mut t.en);
            } else if name.ends_with("texts/ja_JP.lang") {
                parse_lang(text, &mut t.ja);
            }
        }
    }
    let addon = t.en.len().max(t.ja.len());
    // 統合版だけのキー（Java に無いもの）
    let mut s = String::new();
    if flate2::read::GzDecoder::new(&include_bytes!("../../data/java/26.3/bedrock_lang.tsv.gz")[..]).read_to_string(&mut s).is_ok() {
        for line in s.lines() {
            let mut it = line.splitn(3, '\t');
            let (Some(k), Some(en), ja) = (it.next(), it.next(), it.next()) else { continue };
            t.en.entry(k.to_string()).or_insert_with(|| linebreak(en));
            if let Some(ja) = ja.filter(|x| !x.is_empty()) {
                t.ja.entry(k.to_string()).or_insert_with(|| linebreak(ja));
            }
        }
    }
    eprintln!("java: 翻訳の表 {} 件（アドオン {addon} 件）", t.en.len());
    t
}

/// その人へ送る間の言語（mod.rs が統合版のパケットを直す前に呼ぶ）
pub(crate) fn set_locale(shared: &Shared, locale: &str) {
    TABLE.get_or_init(|| load(shared));
    JA.with(|c| c.set(locale.to_ascii_lowercase().starts_with("ja")));
}

/// サーバーで直せるキーなら、その文字（引数なし）
fn lookup(key: &str) -> Option<&'static str> {
    let t = TABLE.get()?;
    let ja = JA.with(|c| c.get());
    if ja {
        if let Some(v) = t.ja.get(key) {
            return Some(v);
        }
    }
    t.en.get(key).map(|s| s.as_str())
}

/// "%s"・"%1$s"・"%d"・"%%" に引数を入れる
fn fill(pat: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(pat.len());
    let b = pat.as_bytes();
    let (mut i, mut next) = (0usize, 0usize);
    while i < b.len() {
        if b[i] != b'%' {
            let ch = pat[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let rest = &b[i + 1..];
        if rest.first() == Some(&b'%') {
            out.push('%');
            i += 2;
            continue;
        }
        if matches!(rest.first(), Some(b's' | b'd')) {
            out.push_str(args.get(next).map(|s| s.as_str()).unwrap_or(""));
            next += 1;
            i += 2;
            continue;
        }
        let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            let n: usize = pat[i + 1..i + 1 + digits].parse().unwrap_or(1);
            let mut len = 1 + digits;
            if rest.get(digits) == Some(&b'$') && matches!(rest.get(digits + 1), Some(b's' | b'd')) {
                len += 2;
            }
            out.push_str(args.get(n.saturating_sub(1)).map(|s| s.as_str()).unwrap_or(""));
            i += len;
            continue;
        }
        out.push('%');
        i += 1;
    }
    out
}

/// 引数の "%キー" を直す（直せないものはそのまま）
fn arg(a: &str) -> String {
    match a.strip_prefix('%').and_then(lookup) {
        Some(v) => v.to_string(),
        None => a.to_string(),
    }
}

/// 翻訳キー → Java の文の部品
pub(crate) fn component(key: &str, args: &[String]) -> Nbt {
    let args: Vec<String> = args.iter().map(|a| arg(a)).collect();
    match lookup(key) {
        Some(p) => Nbt::Str(fill(p, &args)),
        None => super::codec::translate(key, &args),
    }
}

/// 翻訳キー → 文字（rawtext の translate など、文字にしかできない所。直せないものは Java にも無いのでキーのまま）
pub(crate) fn text(key: &str, args: &[String]) -> String {
    let args: Vec<String> = args.iter().map(|a| arg(a)).collect();
    match lookup(key) {
        Some(p) => fill(p, &args),
        None => key.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::fill;

    #[test]
    fn fills() {
        let a = vec!["A".to_string(), "B".to_string()];
        assert_eq!(fill("%s killed %s", &a), "A killed B");
        assert_eq!(fill("%2$s と %1$s", &a), "B と A");
        assert_eq!(fill("100%% %d", &a), "100% A");
        assert_eq!(fill("%1 / %2", &a), "A / B");
    }
}
