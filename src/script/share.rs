//! パックの間で、中身が同じ大きなデータ（翻訳の表など）を 1 つにする（メモリを減らす）。
//!
//! Earth の 5 パックのバンドルには、どれにも `../localization/catalog/all.js`（3.9MB）などが同じ中身で入っていて、
//! パックごとに配列を作ると 5 倍になる。読み込むとき（ファイルはそのまま、メモリの中だけ）に、
//! `//#region …localization/catalog/…` の中の `var|const|let 名前 = <配列・オブジェクトの文字>;` で大きいものを
//! `名前 = __karo_share("ハッシュ", "region", <元の文字>);` に置き換える（2 つ目からは `__karo_share("ハッシュ", "region")`）。
//! 最初のパックが作った物を深く freeze して持ち、ほかのパックには同じ物を渡す（パックごとの文脈は BDS どおり分けたまま。同じ runtime の中なので物は渡せる）。
//! 2 つ目からのパックでは元の文字も読まない（行の数は同じにして、エラーの行番号を変えない）。
//!
//! 書き換えの見張り: そのパックのソースに、名前への代入・push/sort などの書き換え・delete・Object.assign があれば、
//! そのパックには共有せず自分の写しを作る（「共有をやめた: パック・モジュール」と書く）。
//! 見落とした書き換えは、freeze してあるので strict（ES モジュール）では TypeError になる（ほかのパックの物は壊れない）。
//! KARO_SCRIPT_SHARE=0 で止める。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use rquickjs::{Ctx, Persistent, Value};

thread_local! {
    /// ハッシュ → 作った物（同じ runtime のどの文脈へも戻せる）。runtime より先に捨てる（clear）
    static VALS: RefCell<HashMap<String, Persistent<Value<'static>>>> = RefCell::new(HashMap::new());
    /// 準備だけの起動（script::warm）: 動かさないので VALS は空のまま。前のパックまでに出た物を、動かして作った物とみなす
    static WARM: RefCell<Option<(HashSet<String>, HashSet<String>)>> = const { RefCell::new(None) };
}

/// これより小さい物は共有しない
const MIN_BYTES: usize = 64 * 1024;

pub(crate) fn enabled() -> bool {
    std::env::var("KARO_SCRIPT_SHARE").as_deref() != Ok("0")
}

pub(crate) fn get<'js>(ctx: &Ctx<'js>, h: &str) -> Option<Value<'js>> {
    let p = VALS.with(|v| v.borrow().get(h).cloned())?;
    p.restore(ctx).ok()
}

pub(crate) fn put<'js>(ctx: &Ctx<'js>, h: String, v: Value<'js>) {
    VALS.with(|m| m.borrow_mut().insert(h, Persistent::save(ctx, v)));
}

fn has(h: &str) -> bool {
    VALS.with(|v| v.borrow().contains_key(h)) || WARM.with(|w| w.borrow().as_ref().is_some_and(|(done, _)| done.contains(h)))
}

/// 準備だけの起動で、次のパックへ進む。ここまでのパックの物は、ほんとうの起動では作り終えている
/// （書き換えた後の中身が、ほんとうの起動と 1 文字も違わないようにする。違うと翻訳ずみを使えない）
pub(crate) fn warm_next() {
    WARM.with(|w| {
        let mut w = w.borrow_mut();
        let (done, now) = w.get_or_insert_default();
        done.extend(now.drain());
    });
}

/// runtime を捨てる前に呼ぶ（Persistent が残っていると QuickJS が止まる）
pub(crate) fn clear() {
    let _ = VALS.try_with(|v| v.borrow_mut().clear());
}

/// 共有した数（ログ用。"memo" は索引の入れ物なので数えない）
pub(crate) fn count() -> usize {
    VALS.with(|v| v.borrow().keys().filter(|k| *k != "memo").count())
}

fn hash(s: &str) -> String {
    // FNV-1a 64 と長さ
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}-{}", s.len())
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// 文字列を除いた残りに、関数・呼び出し・テンプレートが無い（ただのデータ）か
fn is_plain_literal(lit: &str) -> bool {
    let b = lit.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'"' | b'\'' => {
                i += 1;
                while i < b.len() && b[i] != c {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'`' | b'(' | b')' | b'=' | b';' => return false,
            b'/' if b.get(i + 1).is_some_and(|&n| n == b'/' || n == b'*') => return false,
            _ => {}
        }
        i += 1;
    }
    true
}

/// ソースの中で、その名前を書き換えているか
fn writes_to(src: &str, name: &str) -> bool {
    let b = src.as_bytes();
    let n = name.len();
    let mut from = 0;
    let mut decls = 0;
    while let Some(pos) = src[from..].find(name) {
        let i = from + pos;
        from = i + n;
        if i > 0 && (is_ident(b[i - 1]) || b[i - 1] == b'.') {
            continue;
        }
        if b.get(i + n).is_some_and(|&c| is_ident(c)) {
            continue;
        }
        let before = src[..i].trim_end();
        if before.ends_with("var") || before.ends_with("const") || before.ends_with("let") {
            decls += 1;
            if decls > 1 {
                return true; // 同じ名前の宣言が 2 つ（別の物）。安全側で共有しない
            }
            continue;
        }
        if before.ends_with("delete") || before.ends_with("Object.assign(") || before.ends_with("Object.defineProperty(") || before.ends_with("Object.setPrototypeOf(") {
            return true;
        }
        let rest = src[i + n..].trim_start();
        let rb = rest.as_bytes();
        // 名前 = …（== / => は除く）・名前 += …
        if rb.first() == Some(&b'=') && rb.get(1) != Some(&b'=') && rb.get(1) != Some(&b'>') {
            return true;
        }
        if rb.len() > 1 && b"+-*/%|&^".contains(&rb[0]) && rb[1] == b'=' {
            return true;
        }
        for m in [".push(", ".pop(", ".splice(", ".sort(", ".reverse(", ".shift(", ".unshift(", ".fill(", ".copyWithin(", ".length ="] {
            if rest.starts_with(m) {
                return true;
            }
        }
        // 名前[…] = …
        if rb.first() == Some(&b'[') {
            let mut depth = 0;
            for (k, &c) in rb.iter().enumerate() {
                match c {
                    b'[' => depth += 1,
                    b']' => {
                        depth -= 1;
                        if depth == 0 {
                            let after = rest[k + 1..].trim_start().as_bytes();
                            if after.first() == Some(&b'=') && after.get(1) != Some(&b'=') {
                                return true;
                            }
                            break;
                        }
                    }
                    b'\n' => break,
                    _ => {}
                }
            }
        }
    }
    false
}

/// パックのファイルの元の文字を置き換える。pack はログ用の名前
pub(crate) fn transform(pack: &str, src: String) -> String {
    if !enabled() || !src.contains("//#region") {
        return src;
    }
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    let mut pos = 0;
    while let Some(r) = src[pos..].find("//#region ") {
        let rs = pos + r;
        let line_end = src[rs..].find('\n').map(|k| rs + k + 1).unwrap_or(src.len());
        let path = src[rs + 10..line_end].trim().to_string();
        let Some(re) = src[line_end..].find("//#endregion").map(|k| line_end + k) else { break };
        pos = re;
        if !path.contains("localization/catalog/") {
            continue;
        }
        // region の中の、行頭から始まる宣言
        let body = &src[line_end..re];
        let mut i = 0;
        while i < body.len() {
            let line = &body[i..];
            let le = line.find('\n').map(|k| k + 1).unwrap_or(line.len());
            let kw = ["var ", "const ", "let "].into_iter().find(|k| line.starts_with(k));
            if let Some(kw) = kw {
                let head_end = line[..le].find(" = ").map(|k| k + 3);
                let name = head_end.map(|_| line[kw.len()..line[..le].find(" = ").unwrap()].trim());
                let open = head_end.and_then(|h| line.as_bytes().get(h).copied());
                if let (Some(h), Some(name), Some(open @ (b'[' | b'{'))) = (head_end, name, open) {
                    let close = if open == b'[' { "\n];" } else { "\n};" };
                    if let Some(c) = line.find(close) {
                        let lit = &line[h..c + 2]; // 「[ … ]」
                        let stmt_end = c + 3; // 「;」の後
                        if lit.len() >= MIN_BYTES && name.bytes().all(is_ident) && is_plain_literal(lit) {
                            let abs = line_end + i;
                            if writes_to(&src, name) {
                                eprintln!("script: 共有をやめた: {pack}・{path}（{name} を書き換える所がある。このパックは自分の写し）");
                            } else {
                                let hs = hash(lit);
                                out.push_str(&src[last..abs]);
                                if has(&hs) {
                                    // もうある: 元の文字は読まない（行の数だけそろえる）
                                    let nl = "\n".repeat(lit.matches('\n').count());
                                    out.push_str(&format!("{kw}{name} = globalThis.__karo_share({hs:?}, {path:?});{nl}"));
                                } else {
                                    WARM.with(|w| w.borrow_mut().as_mut().map(|(_, now)| now.insert(hs.clone())));
                                    // 関数で包むと、その関数が元の文字の写しを持つので、式のまま渡す
                                    out.push_str(&format!("{kw}{name} = globalThis.__karo_share({hs:?}, {path:?}, {lit});"));
                                }
                                last = abs + stmt_end;
                            }
                            i += stmt_end;
                            continue;
                        }
                    }
                }
            }
            i += le;
        }
    }
    if last == 0 {
        return src;
    }
    out.push_str(&src[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes() {
        let s = "var a_default = [\n1\n];\nfor (const x of a_default) f(x);\nconst n = a_default.length;\n";
        assert!(!writes_to(s, "a_default"));
        assert!(writes_to(&format!("{s}a_default.push(1);"), "a_default"));
        assert!(writes_to(&format!("{s}a_default[3] = 1;"), "a_default"));
        assert!(writes_to(&format!("{s}a_default = [];"), "a_default"));
        assert!(!writes_to(&format!("{s}if (a_default == null) g();"), "a_default"));
        assert!(!writes_to(&format!("{s}b.a_default = 1;"), "a_default"));
        assert!(writes_to(&format!("{s}Object.assign(a_default, {{}});"), "a_default"));
    }

    #[test]
    fn plain() {
        assert!(is_plain_literal("[\n\t[\"a\", [\"b(c)\"], []],\n\t{ ja_JP: 'x;' }\n]"));
        assert!(!is_plain_literal("[\n\tf(1)\n]"));
        assert!(!is_plain_literal("[\n\t() => 1\n]"));
        assert!(!is_plain_literal("[`a${b}`]"));
    }

    /// 準備だけの起動（何も動かさない）でも、書き換えたあとの中身がほんとうの起動と同じ（違うと翻訳ずみを使えない）
    #[test]
    fn warm_gives_the_same_text() {
        let big = format!("[\n{}\n]", "\t[\"k\", [\"v\"], []],\n".repeat(5000));
        let src = format!("//#region ../localization/catalog/all.js\nvar all_default = {big};\n\n//#endregion\nf(all_default);\n");
        let rt = rquickjs::Runtime::new().unwrap();
        let c = rquickjs::Context::full(&rt).unwrap();
        let real = c.with(|c| {
            let a = transform("a", src.clone());
            put(&c, hash(&big), rquickjs::Value::new_int(c.clone(), 1));
            [a, transform("b", src.clone()), transform("c", src.clone())]
        });
        clear();
        let warm = ["a", "b", "c"].map(|p| {
            warm_next();
            transform(p, src.clone())
        });
        assert_eq!(real, warm);
        assert!(real[0].len() > real[1].len() && real[1] == real[2]);
    }

    #[test]
    fn transform_keeps_lines() {
        let big = format!("[\n{}\n]", "\t[\"k\", [\"v\"], []],\n".repeat(5000));
        let src = format!("import x from \"y\";\n//#region ../localization/catalog/all.js\nvar all_default = {big};\n\n//#endregion\nf(all_default);\n");
        let t = transform("t", src.clone());
        assert!(t.contains("__karo_share("));
        assert_eq!(t.matches('\n').count(), src.matches('\n').count());
        // 書き換えるパックは置き換えない
        let w = format!("{src}all_default.push(1);\n");
        assert_eq!(transform("t", w.clone()), w);
    }
}
