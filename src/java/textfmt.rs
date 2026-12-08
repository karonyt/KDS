//! 統合版の「キーでない文」に with を差し込む（JAVA-PARITY.md V11）。
//! 統合版は rawtext の translate が表に無いとき、その文字をそのまま書式として %s・%%s・%1・%1$s に with を入れる
//! （例 {"translate":"%%s は %%s","with":["A","B"]} → "A は B"）。Java は知らないキーをキーのまま出し、with も入れないので、ここで部品に組む。
use super::codec::Nbt;

/// 書式の印があって引数もあるときだけ、差し込んだ部品（無ければ None）
pub(crate) fn fill(fmt: &str, args: &[Nbt]) -> Option<Nbt> {
    if args.is_empty() || !fmt.contains('%') {
        return None;
    }
    let b = fmt.as_bytes();
    let mut parts: Vec<Nbt> = vec![];
    let mut lit = String::new();
    let mut seq = 0usize;
    let mut used = false;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            // %%s・%s
            let (skip, n) = if b.get(i + 1) == Some(&b'%') && b.get(i + 2) == Some(&b's') {
                (3, None)
            } else if b.get(i + 1) == Some(&b's') {
                (2, None)
            } else {
                // %1・%1$s
                let mut j = i + 1;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j > i + 1 {
                    let n: usize = fmt[i + 1..j].parse().unwrap_or(0);
                    if fmt[j..].starts_with("$s") {
                        j += 2;
                    }
                    (j - i, Some(n.saturating_sub(1)))
                } else {
                    (0, None)
                }
            };
            if skip > 0 {
                let k = n.unwrap_or_else(|| {
                    seq += 1;
                    seq - 1
                });
                if !lit.is_empty() {
                    parts.push(super::textc::inline(&std::mem::take(&mut lit)));
                }
                if let Some(a) = args.get(k) {
                    parts.push(a.clone());
                }
                used = true;
                i += skip;
                continue;
            }
        }
        let ch = fmt[i..].chars().next().unwrap_or(' ');
        lit.push(ch);
        i += ch.len_utf8();
    }
    if !used {
        return None;
    }
    if !lit.is_empty() {
        parts.push(super::textc::inline(&lit));
    }
    Some(super::textc::join(parts))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fills() {
        let a = [Nbt::Str("x1".into()), Nbt::Str("y2".into())];
        let n = fill("Q %%s %%s", &a).unwrap();
        assert_eq!(super::super::textc::plain(&n), "Q x1 y2");
        let n = fill("%2$s-%1", &a).unwrap();
        assert_eq!(super::super::textc::plain(&n), "y2-x1");
        assert!(fill("100%", &a).is_none());
    }
}
