//! T4: Java の書き方のコマンドを、統合版の書き方に読み替える（Java の人が打ったものだけ。play.rs CHAT_COMMAND）。
//! 統合版の書き方で打ったものは、そのまま通る（読み替えるのは Java だけの形のとき）。
//! - 対象の条件: distance=..5 → r=5・distance=3.. → rm=3・limit=N → c=N・level=..5 → l=5・gamemode=x → m=x・sort は外す
//! - /effect give <対象> <効果> [秒] [強さ] [粒を隠す] → /effect <対象> <効果> …・/effect clear <対象> [効果] → /effect <対象> clear
//! - /xp|experience add <対象> <数> [points|levels] → /xp <数>[L] <対象>
//! - /give・/clear・/setblock・/fill・/summon: 物やブロックの後ろの [部品]・{NBT} は外す（統合版に無い）。/clear <対象> <物> <数> → 間に data -1
//! - minecraft: は統合版でも通るのでそのまま

/// 角かっこ・波かっこの中身（入れ子・文字列の中は数えない）を外す
fn strip_brackets(word: &str, open: char, close: char) -> String {
    let mut out = String::new();
    let mut depth = 0;
    let mut quote = false;
    for ch in word.chars() {
        if ch == '"' && depth > 0 {
            quote = !quote;
        }
        if !quote && ch == open {
            depth += 1;
            continue;
        }
        if !quote && ch == close && depth > 0 {
            depth -= 1;
            continue;
        }
        if depth == 0 {
            out.push(ch);
        }
    }
    out
}

/// 空白で分ける（[] {} "" の中の空白では分けない）
fn split(line: &str) -> Vec<String> {
    let mut v = vec![];
    let mut cur = String::new();
    let (mut depth, mut quote) = (0i32, false);
    for ch in line.chars() {
        match ch {
            '"' => quote = !quote,
            '[' | '{' if !quote => depth += 1,
            ']' | '}' if !quote => depth -= 1,
            ' ' if !quote && depth <= 0 => {
                if !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

/// 範囲（..5・3..・3..5・5）→ (下, 上)
fn range(v: &str) -> (Option<&str>, Option<&str>) {
    match v.split_once("..") {
        Some((a, b)) => ((!a.is_empty()).then_some(a), (!b.is_empty()).then_some(b)),
        None => (Some(v), Some(v)),
    }
}

/// 対象（@e[...]）の Java の条件を統合版へ
fn selector(word: &str) -> String {
    let Some(i) = word.find('[') else { return word.to_string() };
    if !word.starts_with('@') || !word.ends_with(']') {
        return word.to_string();
    }
    let head = &word[..i];
    let body = &word[i + 1..word.len() - 1];
    let mut out: Vec<String> = vec![];
    let mut depth = 0;
    let mut part = String::new();
    let mut parts = vec![];
    for ch in body.chars() {
        match ch {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(ch);
    }
    if !part.is_empty() {
        parts.push(part);
    }
    for p in parts {
        let Some((k, v)) = p.split_once('=') else {
            out.push(p);
            continue;
        };
        match k.trim() {
            "distance" => {
                let (lo, hi) = range(v.trim());
                if let Some(l) = lo.filter(|l| *l != "0") {
                    out.push(format!("rm={l}"));
                }
                if let Some(h) = hi {
                    out.push(format!("r={h}"));
                }
            }
            "level" => {
                let (lo, hi) = range(v.trim());
                if let Some(l) = lo {
                    out.push(format!("lm={l}"));
                }
                if let Some(h) = hi {
                    out.push(format!("l={h}"));
                }
            }
            "limit" => out.push(format!("c={}", v.trim())),
            "gamemode" => out.push(format!("m={}", v.trim())),
            "sort" => {}
            "x_rotation" | "y_rotation" => {
                let (lo, hi) = range(v.trim());
                let (a, b) = if k.trim() == "x_rotation" { ("rxm", "rx") } else { ("rym", "ry") };
                if let Some(l) = lo {
                    out.push(format!("{a}={l}"));
                }
                if let Some(h) = hi {
                    out.push(format!("{b}={h}"));
                }
            }
            _ => out.push(p),
        }
    }
    format!("{head}[{}]", out.join(","))
}

/// Java の書き方なら統合版の書き方に（"/" なし）
pub(crate) fn rewrite(line: &str) -> String {
    let mut w = split(line);
    if w.is_empty() {
        return line.to_string();
    }
    for x in w.iter_mut() {
        if x.starts_with('@') && x.contains('[') && (x.contains("distance=") || x.contains("limit=") || x.contains("sort=") || x.contains("level=") || x.contains("gamemode=") || x.contains("_rotation=")) {
            *x = selector(x);
        }
    }
    let cmd = w[0].trim_start_matches("minecraft:").to_lowercase();
    match cmd.as_str() {
        "effect" if w.get(1).map(|s| s.as_str()) == Some("give") => {
            w.remove(1);
        }
        "effect" if w.get(1).map(|s| s.as_str()) == Some("clear") => {
            let target = w.get(2).cloned().unwrap_or_else(|| "@s".into());
            let mut v = vec!["effect".to_string(), target, "clear".to_string()];
            if let Some(e) = w.get(3) {
                v.push(e.clone());
            }
            w = v;
        }
        "xp" | "experience" if w.get(1).map(|s| s.as_str()) == Some("add") && w.len() >= 4 => {
            let levels = w.get(4).is_some_and(|k| k == "levels");
            w = vec!["xp".into(), format!("{}{}", w[3], if levels { "L" } else { "" }), w[2].clone()];
        }
        "give" => {
            if let Some(it) = w.get_mut(2) {
                *it = strip_brackets(&strip_brackets(it, '[', ']'), '{', '}');
            }
        }
        "clear" => {
            if let Some(it) = w.get_mut(2) {
                *it = strip_brackets(&strip_brackets(it, '[', ']'), '{', '}');
            }
            // Java: /clear <対象> <物> <数> → 統合版: /clear <対象> <物> <data> <数>
            if w.len() == 4 && w[3].parse::<i32>().is_ok() {
                w.insert(3, "-1".into());
            }
        }
        "setblock" => {
            if let Some(b) = w.get_mut(4).filter(|b| b.contains('[') && !b.contains("\"")) {
                *b = strip_brackets(&strip_brackets(b, '[', ']'), '{', '}');
            }
        }
        "fill" => {
            if let Some(b) = w.get_mut(7).filter(|b| b.contains('[') && !b.contains("\"")) {
                *b = strip_brackets(&strip_brackets(b, '[', ']'), '{', '}');
            }
        }
        "summon" => {
            if w.last().is_some_and(|x| x.starts_with('{')) {
                w.pop();
            }
        }
        _ => {}
    }
    w.join(" ")
}

#[cfg(test)]
mod tests {
    use super::rewrite;
    #[test]
    fn java_forms() {
        assert_eq!(rewrite("kill @e[type=zombie,distance=..5,limit=1,sort=nearest]"), "kill @e[type=zombie,r=5,c=1]");
        assert_eq!(rewrite("kill @e[distance=3..10]"), "kill @e[rm=3,r=10]");
        assert_eq!(rewrite("effect give @s speed 10 1 true"), "effect @s speed 10 1 true");
        assert_eq!(rewrite("effect clear @s"), "effect @s clear");
        assert_eq!(rewrite("xp add @s 5 levels"), "xp 5L @s");
        assert_eq!(rewrite("xp add @s 30"), "xp 30 @s");
        assert_eq!(rewrite("give @s diamond_sword[enchantments={levels:{sharpness:5}}] 1"), "give @s diamond_sword 1");
        assert_eq!(rewrite("clear @s stone 5"), "clear @s stone -1 5");
        assert_eq!(rewrite("setblock ~ ~ ~ oak_stairs[facing=north]"), "setblock ~ ~ ~ oak_stairs");
        assert_eq!(rewrite("summon zombie ~ ~ ~ {NoAI:1b}"), "summon zombie ~ ~ ~");
        // 統合版の書き方はそのまま
        assert_eq!(rewrite("kill @e[type=cow,c=1]"), "kill @e[type=cow,c=1]");
        assert_eq!(rewrite("setblock ~ ~ ~ oak_stairs [\"weirdo_direction\"=1]"), "setblock ~ ~ ~ oak_stairs [\"weirdo_direction\"=1]");
        assert_eq!(rewrite("tell \"a b\" hi"), "tell \"a b\" hi");
    }
}
