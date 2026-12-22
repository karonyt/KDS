//! コマンド行を読む: 区切り（引用符・セレクタの [] ・ブロックの状態 [] ・JSON の {}）、座標（~ ^）、数、範囲。

/// 1 つの区切り。
#[derive(Clone, Debug)]
pub struct Tok {
    pub s: String,
    /// 行の中の始まりと終わり（バイト）
    pub start: usize,
    pub end: usize,
    pub quoted: bool,
}

/// 対になる閉じ括弧まで進める（引用符の中は数えない）。i は開き括弧の位置。返すのは閉じ括弧の次。
fn skip_brackets(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0i32;
    let mut q = false;
    while i < b.len() {
        let c = b[i];
        if q {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                q = false;
            }
        } else {
            match c {
                b'"' => q = true,
                b'[' | b'{' => depth += 1,
                b']' | b'}' => {
                    depth -= 1;
                    if depth <= 0 {
                        return i + 1;
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    b.len()
}

pub fn tokenize(line: &str) -> Vec<Tok> {
    let b = line.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if b[i] == b'"' {
            // "..."（\" と \\ が使える）
            let mut s = String::new();
            i += 1;
            let mut chars = line[i..].char_indices();
            let mut end = b.len();
            while let Some((k, c)) = chars.next() {
                match c {
                    '\\' => {
                        if let Some((_, n)) = chars.next() {
                            s.push(n);
                        }
                    }
                    '"' => {
                        end = i + k + 1;
                        break;
                    }
                    c => s.push(c),
                }
            }
            i = end;
            out.push(Tok { s, start, end, quoted: true });
            continue;
        }
        if b[i] == b'[' || b[i] == b'{' {
            i = skip_brackets(b, i);
            out.push(Tok { s: line[start..i].to_string(), start, end: i, quoted: false });
            continue;
        }
        while i < b.len() && !b[i].is_ascii_whitespace() {
            if b[i] == b'[' || b[i] == b'{' {
                i = skip_brackets(b, i);
                continue;
            }
            i += 1;
        }
        // 「@e [r=5]」も 1 つのセレクタ（12/22 BDS 1.26.70.3）
        if matches!(line[start..i].to_ascii_lowercase().as_str(), "@s" | "@a" | "@p" | "@r" | "@e" | "@n" | "@initiator") {
            let k = i + b[i..].iter().take_while(|c| c.is_ascii_whitespace()).count();
            if b.get(k) == Some(&b'[') {
                i = skip_brackets(b, k);
            }
        }
        out.push(Tok { s: line[start..i].to_string(), start, end: i, quoted: false });
    }
    out
}

/// commands.generic.syntax の「前」は、BDS では誤りの手前の 10 文字だけ（12/8 BDS 1.26.66 で確かめた）。
pub fn syntax_before(s: &str) -> String {
    let n = s.chars().count();
    s.chars().skip(n.saturating_sub(10)).collect()
}

/// 「後」も 10 文字まで（12/8 BDS で確かめた: " result sc"）。
pub fn syntax_after(s: &str) -> String {
    s.chars().take(10).collect()
}

/// 区切りを順に読む。
pub struct Args<'a> {
    pub line: &'a str,
    pub toks: Vec<Tok>,
    pub i: usize,
    /// 1 つの語に 3 つより多く書いた座標の残り（/fill ~~~~~~ dirt の後ろの ~~~。BDS は続けて読む）
    pub rest: Vec<Coord>,
}

impl<'a> Args<'a> {
    pub fn new(line: &'a str) -> Self {
        Self { line, toks: tokenize(line), i: 0, rest: vec![] }
    }
    pub fn peek(&self) -> Option<&str> {
        self.toks.get(self.i).map(|t| t.s.as_str())
    }
    pub fn next(&mut self) -> Option<String> {
        let t = self.toks.get(self.i)?.s.clone();
        self.i += 1;
        Some(t)
    }
    pub fn done(&self) -> bool {
        self.rest.is_empty() && self.i >= self.toks.len()
    }
    pub fn left(&self) -> usize {
        self.toks.len().saturating_sub(self.i)
    }
    /// 残り全部（元の行のまま）。
    pub fn rest(&mut self) -> Option<&'a str> {
        let t = self.toks.get(self.i)?;
        let s = &self.line[t.start..];
        self.i = self.toks.len();
        Some(s.trim_end())
    }
    /// 次が小文字でこれと同じなら読んで true。
    pub fn eat(&mut self, word: &str) -> bool {
        if self.peek().is_some_and(|p| p.eq_ignore_ascii_case(word)) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    /// 構文の誤り（commands.generic.syntax の引数: 前・その区切り・後）。
    pub fn syntax_params(&self) -> Vec<String> {
        match self.toks.get(self.i) {
            Some(t) => vec![syntax_before(&self.line[..t.start]), self.line[t.start..t.end].to_string(), syntax_after(&self.line[t.end..])],
            None => vec![syntax_before(self.line), String::new(), String::new()],
        }
    }
    pub fn int(&mut self) -> Option<i32> {
        let v = self.peek()?.parse::<i32>().ok()?;
        self.i += 1;
        Some(v)
    }
    pub fn float(&mut self) -> Option<f32> {
        let v = self.peek()?.parse::<f32>().ok()?;
        self.i += 1;
        Some(v)
    }
    pub fn boolean(&mut self) -> Option<bool> {
        let v = match self.peek()? {
            "true" => true,
            "false" => false,
            _ => return None,
        };
        self.i += 1;
        Some(v)
    }

    /// 座標 3 つ（"~1~2~3" のように続けて書いてもよい）。読めなければ位置を戻して None。
    pub fn pos(&mut self) -> Option<[Coord; 3]> {
        let save = self.i;
        let save_rest = self.rest.clone();
        let mut parts: Vec<Coord> = std::mem::take(&mut self.rest);
        while parts.len() < 3 {
            let Some(t) = self.toks.get(self.i) else {
                self.i = save;
                self.rest = save_rest;
                return None;
            };
            if t.quoted {
                self.i = save;
                self.rest = save_rest;
                return None;
            }
            let Some(ps) = split_coords(&t.s) else {
                self.i = save;
                self.rest = save_rest;
                return None;
            };
            parts.extend(ps);
            self.i += 1;
        }
        // 3 つより多ければ、残りは次の座標へ（6 つまで。BDS の /fill ~~~~~~ dirt）
        if parts.len() > 3 {
            if parts.len() > 6 {
                self.i = save;
                self.rest = save_rest;
                return None;
            }
            self.rest = parts.split_off(3);
        }
        let local = parts.iter().filter(|c| c.kind == CoordKind::Local).count();
        if local != 0 && local != 3 {
            self.i = save;
            return None;
        }
        Some([parts[0], parts[1], parts[2]])
    }

    /// 回転 1 つ（~ つきも）。
    pub fn rot(&mut self) -> Option<Coord> {
        let t = self.peek()?;
        let v = split_coords(t)?;
        if v.len() != 1 || v[0].kind == CoordKind::Local {
            return None;
        }
        self.i += 1;
        Some(v[0])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CoordKind {
    Abs,
    /// ~
    Rel,
    /// ^
    Local,
}

#[derive(Clone, Copy, Debug)]
pub struct Coord {
    pub kind: CoordKind,
    pub v: f64,
    /// 小数点の無い絶対座標（tp では x・z をブロックの真ん中にする）
    pub int: bool,
}

/// "~1~-2" → [~1, ~-2]。数でも ~ ^ でもなければ None。
pub fn split_coords(s: &str) -> Option<Vec<Coord>> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut kind = CoordKind::Abs;
    let mut started = false;
    let flush = |cur: &mut String, kind: CoordKind, out: &mut Vec<Coord>| -> Option<()> {
        let v = if cur.is_empty() {
            if kind == CoordKind::Abs {
                return None;
            }
            0.0
        } else {
            cur.parse::<f64>().ok().filter(|v| v.is_finite())?
        };
        out.push(Coord { kind, v, int: kind == CoordKind::Abs && !cur.contains('.') });
        cur.clear();
        Some(())
    };
    for c in s.chars() {
        match c {
            '~' | '^' => {
                if started {
                    flush(&mut cur, kind, &mut out)?;
                }
                kind = if c == '~' { CoordKind::Rel } else { CoordKind::Local };
                started = true;
            }
            '0'..='9' | '.' | '-' | '+' => {
                if !started {
                    started = true;
                    kind = CoordKind::Abs;
                }
                cur.push(c);
            }
            _ => return None,
        }
    }
    if !started {
        return None;
    }
    flush(&mut cur, kind, &mut out)?;
    Some(out)
}

/// 範囲 "1..5"・"..5"・"1.."・"3"（! は呼ぶ側で外す）。
pub fn range_i(s: &str) -> Option<(Option<i32>, Option<i32>)> {
    if let Some((a, b)) = s.split_once("..") {
        let lo = if a.is_empty() { None } else { Some(a.parse().ok()?) };
        let hi = if b.is_empty() { None } else { Some(b.parse().ok()?) };
        if lo.is_none() && hi.is_none() {
            return None;
        }
        Some((lo, hi))
    } else {
        let v = s.parse().ok()?;
        Some((Some(v), Some(v)))
    }
}

pub fn in_range(v: i32, r: (Option<i32>, Option<i32>)) -> bool {
    r.0.is_none_or(|lo| v >= lo) && r.1.is_none_or(|hi| v <= hi)
}

/// "key=value,key2=!v,..." を上の段のカンマで分ける（{} [] "" の中は分けない）。
pub fn split_top(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut depth = 0i32;
    let mut q = false;
    let mut cur = String::new();
    let mut esc = false;
    for c in s.chars() {
        if q {
            cur.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                q = false;
            }
            continue;
        }
        match c {
            '"' => {
                q = true;
                cur.push(c);
            }
            '{' | '[' => {
                depth += 1;
                cur.push(c);
            }
            '}' | ']' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// 引用符を外す（"a b" → a b）。
pub fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        t.to_string()
    }
}

/// ブロックの状態 ["a"="b",'c'=1,"d"=true]（BDS は = 、古い形の : も読む）。
pub fn block_states(s: &str) -> Option<Vec<(String, StateVal)>> {
    let inner = s.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut out = vec![];
    for part in split_top(inner) {
        let (k, v) = part.split_once('=').or_else(|| part.split_once(':'))?;
        let k = unquote(k);
        let v = v.trim();
        let val = if v.starts_with('"') {
            StateVal::Str(unquote(v))
        } else if v == "true" || v == "false" {
            StateVal::Bool(v == "true")
        } else if let Ok(i) = v.parse::<i32>() {
            StateVal::Int(i)
        } else {
            StateVal::Str(v.to_string())
        };
        out.push((k, val));
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateVal {
    Str(String),
    Int(i32),
    Bool(bool),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tokens() {
        let t = tokenize(r#"tp @a[r=5, name="a b"] ~1~2~3 "x \"y\"" stone ["a"="b c"] {"rawtext":[{"text":"hi there"}]}"#);
        let s: Vec<&str> = t.iter().map(|t| t.s.as_str()).collect();
        assert_eq!(s, vec!["tp", r#"@a[r=5, name="a b"]"#, "~1~2~3", "x \"y\"", "stone", r#"["a"="b c"]"#, r#"{"rawtext":[{"text":"hi there"}]}"#]);
        let mut a = Args::new("~ ~1 ~-2 ^ ^ ^5 1 2.5 3");
        let p = a.pos().unwrap();
        assert_eq!(p[2].v, -2.0);
        assert!(a.pos().is_some());
        let p = a.pos().unwrap();
        assert!(p[0].int && !p[1].int);
        let mut a = Args::new("~~5~");
        assert!(a.pos().is_some());
        assert_eq!(range_i("..5"), Some((None, Some(5))));
        assert_eq!(block_states(r#"["color"="red","open_bit"=true,"age"=3]"#).unwrap().len(), 3);
        assert_eq!(split_top(r#"r=5,scores={a=1,b=2..},name="x,y""#).len(), 3);
    }
}
