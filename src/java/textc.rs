//! 統合版の文字 → Java の文字の部品。翻訳キーの入る道（Text の全種類・CommandOutput・SetTitle・ボスバー・rawtext・フォーム）は全部ここを通す。
//! - "%キー"（英字で始まり . を含む。例 "§e%multiplayer.player.joined"・"…%item.karo:x.name…"）は文の途中でも直す。
//!   サーバーの表（lang.rs: アドオンの RP の texts・統合版だけのキー）にあれば文字に、無ければ Java の translate（Java のキーならその人の言語で出る）。
//! - rawtext の translate は with（文字の並び・{"rawtext":[..]}）ごと部品にする（文字にしてしまうと Java にあるキーがキーのまま出る）。
//! - NBT のリストは同じ型でないと読めないので、部品を並べるときは文字も {"text":..} にそろえる。
use super::codec::{self, Nbt};
use serde_json::Value;

/// サーバーの表で直せるキーか
fn known(key: &str) -> bool {
    super::lang::text(key, &[]) != key
}

/// s[i] が '%' のとき、続くキーの終わり（キーでなければ None）
fn key_end(s: &str, i: usize) -> Option<usize> {
    let b = s.as_bytes();
    let start = i + 1;
    if !b.get(start).is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut j = start;
    while j < b.len() && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'.' | b'_' | b':' | b'-')) {
        j += 1;
    }
    // 終わりの . は文の句点（"…%foo.bar." など）
    while j > start && b[j - 1] == b'.' {
        j -= 1;
    }
    s[start..j].contains('.').then_some(j)
}

/// 並べた部品（文字は {"text":..} にそろえる）
pub(crate) fn join(parts: Vec<Nbt>) -> Nbt {
    let mut parts = parts;
    if parts.len() == 1 {
        return parts.pop().unwrap();
    }
    let parts = parts.into_iter().map(|p| match p {
        Nbt::Str(t) => Nbt::Compound(vec![("text".into(), Nbt::Str(t))]),
        other => other,
    });
    Nbt::Compound(vec![("text".into(), Nbt::Str(String::new())), ("extra".into(), Nbt::List(parts.collect()))])
}

/// 文の途中の "%キー" を直す（§ の書式はそのまま。Java のキーは translate の部品にして、前の書式を付け直す）
pub(crate) fn inline(s: &str) -> Nbt {
    if !s.contains('%') {
        return codec::legacy(s);
    }
    let mut parts: Vec<Nbt> = vec![];
    let mut buf = String::new();
    // 今効いている § の書式（§r で消える・色で書式も消える）
    let mut style = String::new();
    let mut i = 0;
    while i < s.len() {
        let ch = s[i..].chars().next().unwrap();
        if ch == '§' {
            if let Some(k) = s[i + 2..].chars().next() {
                match k {
                    'r' => style.clear(),
                    'k'..='o' if k != 'm' && k != 'n' => {
                        style.push('§');
                        style.push(k);
                    }
                    _ => {
                        style.clear();
                        style.push('§');
                        style.push(k);
                    }
                }
                buf.push('§');
                buf.push(k);
                i += 2 + k.len_utf8();
                continue;
            }
        }
        if ch == '%' {
            if let Some(end) = key_end(s, i) {
                let key = &s[i + 1..end];
                if known(key) {
                    buf.push_str(&super::lang::text(key, &[]));
                } else {
                    if !buf.is_empty() {
                        parts.push(codec::legacy(&buf));
                    }
                    let (_, st) = super::play::legacy_style(&style);
                    let mut c = vec![("translate".to_string(), Nbt::Str(key.into()))];
                    c.extend(st);
                    parts.push(Nbt::Compound(c));
                    buf = style.clone();
                }
                i = end;
                continue;
            }
        }
        buf.push(ch);
        i += ch.len_utf8();
    }
    if parts.is_empty() {
        return codec::legacy(&buf);
    }
    if !buf.is_empty() && buf != style {
        parts.push(codec::legacy(&buf));
    }
    join(parts)
}

/// 部品を文字に（サーバーの表で直せるものだけ直す。フォームなど文字しか置けない所）
pub(crate) fn plain(n: &Nbt) -> String {
    match n {
        Nbt::Str(t) => t.clone(),
        Nbt::Compound(c) => {
            let mut out = String::new();
            let get = |k: &str| c.iter().find(|(n, _)| n == k).map(|(_, v)| v);
            if let Some(Nbt::Str(t)) = get("text") {
                out.push_str(t);
            }
            if let Some(Nbt::Str(k)) = get("translate") {
                let args: Vec<String> = match get("with") {
                    Some(Nbt::List(l)) => l.iter().map(plain).collect(),
                    _ => vec![],
                };
                out.push_str(&super::lang::text(k, &args));
            }
            if let Some(Nbt::List(l)) = get("extra") {
                for x in l {
                    out.push_str(&plain(x));
                }
            }
            out
        }
        _ => String::new(),
    }
}

/// 翻訳キーと引数（部品）→ 部品。キーの前の § の書式（"§e%key"）も扱う
pub(crate) fn translate(key: &str, args: Vec<Nbt>) -> Nbt {
    // キーでない文（"Q %%s %%s"）: 統合版と同じく with を差し込む（textfmt.rs）
    if let Some(n) = super::textfmt::fill(key, &args) {
        return n;
    }
    // "§e%key" のように前に書式があるもの・"%key"
    if let Some(i) = key.find('%') {
        let (pre, k) = key.split_at(i);
        if key_end(key, i) == Some(key.len()) {
            let t = translate(&k[1..], args);
            if pre.is_empty() {
                return t;
            }
            let (rest, style) = super::play::legacy_style(pre);
            let mut c = match t {
                Nbt::Compound(v) => v,
                other => vec![("text".into(), Nbt::Str(String::new())), ("extra".into(), Nbt::List(vec![Nbt::Compound(vec![("text".into(), other)])]))],
            };
            c.extend(style);
            return if rest.is_empty() { Nbt::Compound(c) } else { join(vec![codec::legacy(&rest), Nbt::Compound(c)]) };
        }
        // キーの中に文が混ざっている（"§a%foo.bar §7…"）: 文として直す（引数は使わない）
        return inline(key);
    }
    if !key.contains('.') || key.contains(' ') {
        return inline(key);
    }
    if known(key) {
        if args.iter().all(|a| matches!(a, Nbt::Str(_))) {
            let args: Vec<String> = args.iter().map(plain).collect();
            return super::lang::component(key, &args);
        }
        // 引数に部品（Java の translate など）がある: サーバーの文の型に、部品のまま差し込む
        let ph: Vec<String> = (0..args.len()).map(|i| format!("\u{E000}{i}\u{E001}")).collect();
        let pat = super::lang::text(key, &ph);
        let mut args: Vec<Option<Nbt>> = args.into_iter().map(Some).collect();
        let mut parts = vec![];
        let mut rest = pat.as_str();
        while let Some(i) = rest.find('\u{E000}') {
            let Some(j) = rest[i..].find('\u{E001}') else { break };
            if i > 0 {
                parts.push(inline(&rest[..i]));
            }
            let n: usize = rest[i + '\u{E000}'.len_utf8()..i + j].parse().unwrap_or(usize::MAX);
            if let Some(a) = args.get_mut(n).and_then(Option::take) {
                parts.push(a);
            }
            rest = &rest[i + j + '\u{E001}'.len_utf8()..];
        }
        if !rest.is_empty() {
            parts.push(inline(rest));
        }
        return if parts.is_empty() { Nbt::Str(String::new()) } else { join(parts) };
    }
    let mut c = vec![("translate".to_string(), Nbt::Str(key.into()))];
    if !args.is_empty() {
        let all_str = args.iter().all(|a| matches!(a, Nbt::Str(_)));
        let l = if all_str { args } else { args.into_iter().map(|a| if let Nbt::Str(t) = a { Nbt::Compound(vec![("text".into(), Nbt::Str(t))]) } else { a }).collect() };
        c.push(("with".into(), Nbt::List(l)));
    }
    Nbt::Compound(c)
}

/// 統合版の引数（文字）: "%キー" ならそれも直す
pub(crate) fn arg(a: &str) -> Nbt {
    inline(a)
}

/// Text（翻訳）・CommandOutput のキーと引数
pub(crate) fn tr(key: &str, args: &[String]) -> Nbt {
    translate(key, args.iter().map(|a| arg(a)).collect())
}

/// rawtext の 1 つの項目
fn raw_part(x: &Value) -> Nbt {
    if let Some(t) = x.get("text").and_then(|v| v.as_str()) {
        return inline(t);
    }
    if let Some(k) = x.get("translate").and_then(|v| v.as_str()) {
        let args: Vec<Nbt> = match x.get("with") {
            Some(Value::Array(a)) => a.iter().map(|v| v.as_str().map(arg).unwrap_or_else(|| Nbt::Str(v.to_string()))).collect(),
            Some(v @ Value::Object(_)) => v.get("rawtext").and_then(|r| r.as_array()).map(|a| a.iter().map(raw_part).collect()).unwrap_or_default(),
            _ => vec![],
        };
        return translate(k, args);
    }
    if x.get("rawtext").is_some() {
        return rawtext_value(x);
    }
    Nbt::Str(String::new())
}

fn rawtext_value(v: &Value) -> Nbt {
    match v.get("rawtext").and_then(|a| a.as_array()) {
        Some(a) if !a.is_empty() => join(a.iter().map(raw_part).collect()),
        _ => Nbt::Str(String::new()),
    }
}

/// rawtext の JSON（{"rawtext":[..]}）→ 部品。JSON でなければ文として
pub(crate) fn rawtext(j: &str) -> Nbt {
    match serde_json::from_str::<Value>(j) {
        Ok(v @ Value::Object(_)) => rawtext_value(&v),
        _ => inline(j),
    }
}

/// フォームの文（文字・{"rawtext":..}・{"translate":..}）→ 文字。統合版のフォームは文字がまるごとキーでも直す
pub(crate) fn form_text(v: &Value) -> String {
    match v {
        Value::String(t) => {
            // 文字全体がキー（統合版のフォームはそのまま訳す）
            let k = t.trim();
            if !k.is_empty() && !k.contains('%') && !k.contains(' ') && known(k) {
                super::lang::text(k, &[])
            } else {
                plain(&inline(t))
            }
        }
        Value::Object(_) if v.get("rawtext").is_some() => plain(&rawtext_value(v)),
        Value::Object(_) => plain(&raw_part(v)),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(n: &Nbt) -> String {
        match n {
            Nbt::Str(s) => format!("{s:?}"),
            Nbt::Compound(c) => format!("{{{}}}", c.iter().map(|(k, v)| format!("{k}:{}", js(v))).collect::<Vec<_>>().join(",")),
            Nbt::List(l) => format!("[{}]", l.iter().map(js).collect::<Vec<_>>().join(",")),
            _ => "?".into(),
        }
    }

    #[test]
    fn inline_keys() {
        // 表が無いとき: Java の translate になる
        assert_eq!(js(&inline("hello")), "\"hello\"");
        assert_eq!(js(&inline("§e%multiplayer.player.joined")), "{text:\"\",extra:[{text:\"§e\"},{translate:\"multiplayer.player.joined\",color:\"yellow\"}]}");
        assert_eq!(js(&inline("50% off. %foo")), "\"50% off. %foo\"");
        assert_eq!(js(&inline("a %gui.done.")), "{text:\"\",extra:[{text:\"a \"},{translate:\"gui.done\"},{text:\".\"}]}");
    }

    #[test]
    fn rawtext_translate_with() {
        let n = rawtext(r#"{"rawtext":[{"text":"§a"},{"translate":"death.attack.mob","with":{"rawtext":[{"text":"A"},{"translate":"entity.minecraft.zombie"}]}}]}"#);
        assert_eq!(js(&n), "{text:\"\",extra:[{text:\"§a\"},{translate:\"death.attack.mob\",with:[{text:\"A\"},{translate:\"entity.minecraft.zombie\"}]}]}");
        let n = tr("§e%multiplayer.player.left", &["Bob".into()]);
        assert_eq!(js(&n), "{translate:\"multiplayer.player.left\",with:[\"Bob\"],color:\"yellow\"}");
    }
}
