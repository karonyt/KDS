//! バニラのコマンドを隠す・使える段を変える（運営の設定。12/20 かろんさんの依頼）。
//! 表は作業フォルダの karo-commands.txt（環境変数 KARO_COMMANDS_FILE で場所を変えられる）。1 行 1 件:
//!   hide <名前>                                    … 補完に出さず、プレイヤーが直接打つと「知らないコマンド」
//!   level <名前> <any|gamedirectors|admin|host|owner> … 送る段と、打ったときに確かめる段を変える
//!   # で始まる行はコメント
//! 名前は別名でもよい（tp → teleport）。表には BDS の正式な名前で書き戻す。
//! コマンドブロック・execute の中・アドオンの runCommand・コンソールからは hide でも止めない（level は効く）。
//! ゲーム内では /karocmd（オペレーター）とコンソールの karocmd で変える（すぐ書き、居る全員へ送り直す）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Rules {
    pub hidden: BTreeSet<String>,
    pub levels: BTreeMap<String, u8>,
}

/// 隠せない・段を変えられないコマンド（運営が締め出されないように）
pub const PROTECTED: &[&str] = &["karocmd", "op", "deop", "permission", "stop"];

pub const LEVELS: [&str; 5] = ["any", "gamedirectors", "admin", "host", "owner"];

static RULES: OnceLock<RwLock<Rules>> = OnceLock::new();
/// 表が変わるたびに増える（作った AvailableCommands を作り直す合図）
static GEN: AtomicU64 = AtomicU64::new(0);

pub fn generation() -> u64 {
    GEN.load(Ordering::Relaxed)
}

fn path() -> std::path::PathBuf {
    std::env::var_os("KARO_COMMANDS_FILE").map(Into::into).unwrap_or_else(|| "karo-commands.txt".into())
}

fn rules() -> &'static RwLock<Rules> {
    RULES.get_or_init(|| {
        let r = std::fs::read_to_string(path()).map(|t| parse(&t).0).unwrap_or_default();
        if r != Rules::default() {
            crate::console::log(crate::console::Level::Info, &format!("[karo] コマンドの設定: 隠す {}・段を変える {}（{}）", r.hidden.len(), r.levels.len(), path().display()));
        }
        RwLock::new(r)
    })
}

pub fn level_num(s: &str) -> Option<u8> {
    LEVELS.iter().position(|l| l.eq_ignore_ascii_case(s)).map(|i| i as u8)
}

/// 名前・別名 → BDS の正式な名前（BDS の表に無ければ None）
pub fn canonical(name: &str) -> Option<String> {
    let n = name.trim().trim_start_matches('/').to_ascii_lowercase();
    let n = n.strip_prefix("minecraft:").unwrap_or(&n);
    super::command_tree::tree().get(n).map(|c| c.name.clone())
}

fn protected(canon: &str) -> bool {
    PROTECTED.contains(&canon)
}

/// 表の文 → 決まり（読めなかった行の説明も返す）
pub fn parse(text: &str) -> (Rules, Vec<String>) {
    let mut r = Rules::default();
    let mut bad = vec![];
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let t: Vec<&str> = line.split_whitespace().collect();
        let res = match t.as_slice() {
            ["hide", n] => canonical(n).filter(|c| !protected(c)).map(|c| {
                r.hidden.insert(c);
            }),
            ["level", n, l] => match (canonical(n).filter(|c| !protected(c)), level_num(l)) {
                (Some(c), Some(l)) => {
                    r.levels.insert(c, l);
                    Some(())
                }
                _ => None,
            },
            _ => None,
        };
        if res.is_none() {
            bad.push(format!("{} 行目: {line}", i + 1));
        }
    }
    (r, bad)
}

pub fn render(r: &Rules) -> String {
    let mut s = String::from("# KDS のコマンドの設定（/karocmd で変えると書き直される）\n# hide <名前> / level <名前> <any|gamedirectors|admin|host|owner>\n");
    for n in &r.hidden {
        s.push_str(&format!("hide {n}\n"));
    }
    for (n, l) in &r.levels {
        s.push_str(&format!("level {n} {}\n", LEVELS[*l as usize]));
    }
    s
}

/// 隠しているか（名前・別名）
pub fn is_hidden(name: &str) -> bool {
    let r = rules().read().unwrap();
    if r.hidden.is_empty() {
        return false;
    }
    canonical(name).is_some_and(|c| r.hidden.contains(&c))
}

/// 変えた段（BDS の正式な名前で）
pub fn level_override(canon: &str) -> Option<u8> {
    rules().read().unwrap().levels.get(canon).copied()
}

/// その時点の決まりの写し
pub fn snapshot() -> Rules {
    rules().read().unwrap().clone()
}

fn save(r: &Rules) -> std::io::Result<()> {
    let p = path();
    let tmp = p.with_extension("txt.new");
    std::fs::write(&tmp, render(r))?;
    std::fs::rename(&tmp, &p)
}

/// /karocmd の中身。(成功か, 返事の行, 送り直しが要るか)
pub fn karocmd(args: &str) -> (bool, Vec<String>, bool) {
    let t: Vec<&str> = args.split_whitespace().collect();
    let usage = || (false, vec!["使い方: /karocmd hide <名前> | show <名前> | level <名前> <any|gamedirectors|admin|host|owner> | reset <名前> | list | reload".to_string()], false);
    let Some(op) = t.first().map(|s| s.to_ascii_lowercase()) else { return usage() };
    match op.as_str() {
        "list" => {
            let r = snapshot();
            let mut l = vec![format!("隠している: {}", if r.hidden.is_empty() { "なし".to_string() } else { r.hidden.iter().cloned().collect::<Vec<_>>().join(", ") })];
            l.push(format!(
                "段を変えた: {}",
                if r.levels.is_empty() { "なし".to_string() } else { r.levels.iter().map(|(n, v)| format!("{n}={}", LEVELS[*v as usize])).collect::<Vec<_>>().join(", ") }
            ));
            (true, l, false)
        }
        "reload" => {
            let text = std::fs::read_to_string(path()).unwrap_or_default();
            let (r, bad) = parse(&text);
            let mut l = vec![format!("読み直した: 隠す {}・段を変える {}", r.hidden.len(), r.levels.len())];
            l.extend(bad.into_iter().map(|b| format!("読めない行（無視）: {b}")));
            *rules().write().unwrap() = r;
            GEN.fetch_add(1, Ordering::Relaxed);
            (true, l, true)
        }
        "hide" | "show" | "reset" | "level" => {
            let Some(name) = t.get(1) else { return usage() };
            let Some(c) = canonical(name) else { return (false, vec![format!("そのコマンドはありません: {name}（バニラのコマンドだけ）")], false) };
            if protected(&c) {
                return (false, vec![format!("/{c} は隠したり段を変えたりできません（運営が締め出されないように）")], false);
            }
            let mut r = rules().write().unwrap();
            let before = r.clone();
            let msg = match op.as_str() {
                "hide" => {
                    r.hidden.insert(c.clone());
                    format!("/{c} を隠しました")
                }
                "show" => {
                    r.hidden.remove(&c);
                    format!("/{c} を出しました")
                }
                "reset" => {
                    r.hidden.remove(&c);
                    r.levels.remove(&c);
                    format!("/{c} を元に戻しました")
                }
                _ => {
                    let Some(l) = t.get(2).and_then(|s| level_num(s)) else {
                        drop(r);
                        return usage();
                    };
                    r.levels.insert(c.clone(), l);
                    format!("/{c} の段を {} にしました", LEVELS[l as usize])
                }
            };
            if *r == before {
                return (true, vec![format!("{msg}（変わりなし）")], false);
            }
            if let Err(e) = save(&r) {
                *r = before;
                return (false, vec![format!("{} に書けませんでした: {e}", path().display())], false);
            }
            drop(r);
            GEN.fetch_add(1, Ordering::Relaxed);
            (true, vec![msg], true)
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_aliases_and_protected() {
        let (r, bad) = parse("# c\nhide tp\nhide minecraft:me\nlevel msg any\nhide op\nlevel stop any\nlevel give wizard\nhide nosuch\n");
        assert!(r.hidden.contains("teleport") && r.hidden.contains("me"), "{r:?}");
        assert_eq!(r.levels.get("tell"), Some(&0));
        assert!(!r.hidden.contains("op") && !r.levels.contains_key("stop"));
        assert_eq!(bad.len(), 4, "{bad:?}");
        // 書き戻して読むと同じ
        assert_eq!(parse(&render(&r)).0, r);
    }

    #[test]
    fn karocmd_flow() {
        let dir = std::env::temp_dir().join(format!("karocmd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("karo-commands.txt");
        // SAFETY: この試験だけが使う環境変数
        unsafe { std::env::set_var("KARO_COMMANDS_FILE", &f) };
        let g0 = generation();
        assert!(karocmd("hide w").0);
        assert!(is_hidden("tell") && is_hidden("/msg"));
        assert!(generation() > g0);
        assert!(karocmd("level daylock any").0);
        assert_eq!(level_override("daylock"), Some(0));
        assert!(!karocmd("hide op").0);
        assert!(!karocmd("hide karocmd").0);
        assert!(!karocmd("level daylock wizard").0);
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("hide tell") && text.contains("level daylock any"), "{text}");
        assert!(karocmd("show tell").0);
        assert!(!is_hidden("w"));
        assert!(karocmd("reset daylock").0);
        assert_eq!(level_override("daylock"), None);
        std::fs::write(&f, "hide camerashake\n").unwrap();
        assert!(karocmd("reload").0);
        assert!(is_hidden("camerashake"));
        assert!(karocmd("reset camerashake").0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
