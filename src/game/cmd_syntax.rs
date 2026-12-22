//! コマンド 1 行の形を、BDS の AvailableCommands の並び（オーバーロード）で確かめる。
//!
//! BDS は行の全部を読んでから動く: 余分な語・足りない語・型の違う語があれば、何もせずに commands.generic.syntax
//! （前 10 文字・その語・後 10 文字）だけを返す。前は各コマンドが前から順に読んでいたので、余分な語を見逃したり、
//! 誤りの位置が違ったりした。どの並びにも合わないときは、いちばん先まで読めた並びの、読めなかった語を指す。
//!
//! アイテム・ブロック・実体・効果などの名前は、パックが足した物があるので、ここでは語であることだけを見る（無い名前は各コマンドが断る）。

use super::selector;

/// 1 つの欄の型（数の欄は AvailableCommands の型の番号）
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// 決まった語（小文字）
    Words(Vec<String>),
    /// 名前（引用符も可。ここでは中身を見ない）。/ と < は名前に入らない（12/22 BDS: loot … loot entities/pig は / が誤り）
    Name,
    /// / を含んでよい名前（function a/b）
    Path,
    Int,
    /// 数＋単位の 1 文字（5t・5s・5d）
    Suffixed(String),
    Float,
    /// 数か ~数
    Rot,
    /// 整数か *
    WildInt,
    /// = += -= *= /= %= < > ><
    Operator,
    /// < <= = >= >
    Compare,
    Selector,
    /// セレクタか *
    WildSelector,
    /// 1・1..5・..5・5..・!1
    Range,
    Pos,
    /// 残り全部（文・JSON の文）
    Rest,
    Json,
    /// ["a"="b"]
    States,
    /// execute の次の段
    Chain,
    /// 別のコマンド（run のあと）
    Command,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub kind: Kind,
    pub optional: bool,
}

/// 語の区切り（BDS の読み手が 1 文字ずつの記号として読むもの）
fn is_mark(c: u8) -> bool {
    matches!(c, b'[' | b']' | b'{' | b'}' | b'=' | b',' | b'!' | b'"')
}

pub fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// at から始まる 1 語の終わり（記号は 1 文字、引用符は閉じるまで、@ は @x まで）
pub fn lexeme(s: &str, at: usize) -> usize {
    let b = s.as_bytes();
    let Some(&c) = b.get(at) else { return at };
    if c == b'"' {
        return quoted(s, at).map(|x| x.1).unwrap_or(b.len());
    }
    if is_mark(c) {
        return at + 1;
    }
    let mut i = at + 1;
    while i < b.len() && !b[i].is_ascii_whitespace() && !is_mark(b[i]) && b[i] != b'<' && !(matches!(c, b'~' | b'^') && matches!(b[i], b'~' | b'^')) {
        i += 1;
    }
    i
}

/// "…"（\" と \\）。返すのは中身と、閉じ引用符の次
pub fn quoted(s: &str, at: usize) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.get(at) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut it = s[at + 1..].char_indices();
    while let Some((k, c)) = it.next() {
        match c {
            '\\' => {
                if let Some((_, n)) = it.next() {
                    out.push(n);
                }
            }
            '"' => return Some((out, at + 1 + k + 1)),
            c => out.push(c),
        }
    }
    None
}

/// 括弧の対の終わりの次（引用符の中は数えない）。閉じていなければ None
fn brackets(s: &str, at: usize) -> Option<usize> {
    let b = s.as_bytes();
    let (mut d, mut i) = (0i32, at);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i = quoted(s, i)?.1;
                continue;
            }
            b'[' | b'{' => d += 1,
            b']' | b'}' => {
                d -= 1;
                if d <= 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// 座標 1 つ（~5・^-1.5・12・-3.5）。返すのは終わりの位置と ^ か
fn coord(s: &str, at: usize) -> Option<(usize, bool)> {
    let b = s.as_bytes();
    let mut i = at;
    let mark = matches!(b.get(i), Some(b'~' | b'^'));
    let local = b.get(i) == Some(&b'^');
    if mark {
        i += 1;
    }
    let st = i;
    if matches!(b.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == digits {
        return if mark && st == i { Some((i, local)) } else { None };
    }
    s[st..i].trim_start_matches('+').parse::<f64>().ok()?;
    // 数のすぐ後ろに字が続くもの（5x）は数ではない
    if i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'~' | b'^') && !is_mark(b[i]) {
        return None;
    }
    Some((i, local))
}

thread_local! {
    /// 32 ビットに入らなかった整数（合った並びのもの。commands.generic.num.invalid で返す）
    pub static BIG: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// 整数か（桁は問わない。32 ビットに入らなければ BIG に覚える）
fn whole(n: &str) -> bool {
    let d = n.strip_prefix(['+', '-']).unwrap_or(n);
    let ok = !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit());
    if ok && n.trim_start_matches('+').parse::<i32>().is_err() {
        BIG.with(|b| b.borrow_mut().get_or_insert_with(|| n.to_string()).truncate(64));
    }
    ok
}

/// 1 つの欄を読む。Ok(次の位置) か Err(読めなかった語の位置)
fn one(line: &str, at: usize, k: &Kind, chain: &dyn Fn(usize) -> Result<(), usize>, cmd: &dyn Fn(usize) -> Result<(), usize>) -> Result<usize, usize> {
    let b = line.as_bytes();
    let at = skip_ws(b, at);
    if at >= b.len() {
        // 文は空でも通す（kick <名前>・scriptevent <id>。文が要るコマンドは、そのコマンドが断る）
        return if *k == Kind::Rest { Ok(at) } else { Err(at) };
    }
    let end = lexeme(line, at);
    let w = &line[at..end];
    let ok = |c: bool| if c { Ok(end) } else { Err(at) };
    match k {
        Kind::Words(v) => {
            ok(v.iter().any(|x| x.eq_ignore_ascii_case(w)))
        }
        Kind::Name | Kind::Path => match b[at] {
            b'"' => quoted(line, at).map(|x| x.1).ok_or(at),
            c if is_mark(c) => Err(at),
            // 頭と終わりの : は名前ではない（12/22 BDS: structure save a: … は : を指す）
            b':' | b'<' => Err(at),
            _ if *k == Kind::Name && w.contains('/') => Err(at + w.find('/').unwrap_or(0)),
            _ if w.ends_with(':') => Err(end - 1),
            _ => Ok(end),
        },
        Kind::Int => ok(whole(w)),
        Kind::Suffixed(x) => ok(w.to_ascii_lowercase().strip_suffix(x.to_ascii_lowercase().as_str()).is_some_and(whole)),
        Kind::Float => ok(!w.ends_with(|c: char| c.is_ascii_alphabetic()) && w.parse::<f64>().is_ok()),
        Kind::Rot => match coord(line, at) {
            Some((e, false)) => Ok(e),
            _ => Err(at),
        },
        Kind::WildInt => ok(w == "*" || whole(w)),
        Kind::Operator | Kind::Compare => {
            // = は記号なので、空白まで（または 2 文字まで）を 1 つとして読む
            let mut e = at;
            while e < b.len() && matches!(b[e], b'=' | b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>') && e < at + 2 {
                e += 1;
            }
            let t = &line[at..e];
            // if score は、読めた比較の記号のすぐ後ろから次の欄（12/22 BDS: == は 2 つ目の = が誤り）
            let e = if *k == Kind::Compare && t == "==" { at + 1 } else { e };
            let t = &line[at..e];
            let good = match k {
                Kind::Operator => matches!(t, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "<" | ">" | "><"),
                _ => matches!(t, "=" | "<" | "<=" | ">" | ">="),
            };
            if good { Ok(e) } else { Err(at) }
        }
        Kind::WildSelector if w == "*" => Ok(end),
        Kind::Selector | Kind::WildSelector => match selector::scan(line, at) {
            (Err(selector::ScanErr::Syntax(p, _)), _) => Err(p),
            // 中身の誤り（半径が負など）は、使う側が言う
            (_, e) => Ok(e),
        },
        Kind::Range => {
            let (s, e) = if b[at] == b'!' { (at + 1, lexeme(line, at + 1)) } else { (at, end) };
            if super::cmd_parse::range_i(&line[s..e]).is_some() { Ok(e) } else { Err(at) }
        }
        Kind::Pos => {
            let (mut i, mut locals) = (at, 0);
            for n in 0..3 {
                i = skip_ws(b, i);
                if i >= b.len() {
                    return Err(b.len());
                }
                let Some((e, l)) = coord(line, i) else { return Err(i) };
                locals += l as i32;
                if locals != 0 && locals != n + 1 {
                    return Err(i);
                }
                i = e;
            }
            Ok(i)
        }
        Kind::Rest => Ok(b.len()),
        Kind::Json => {
            if matches!(b[at], b'{' | b'[') {
                // 閉じていない JSON は、行の終わりを指す（12/22 BDS）
                brackets(line, at).ok_or(b.len())
            } else {
                Err(at)
            }
        }
        Kind::States => {
            if b[at] == b'[' {
                Ok(brackets(line, at).unwrap_or(b.len()))
            } else {
                Err(at)
            }
        }
        Kind::Chain => chain(at).map(|_| b.len()),
        Kind::Command => cmd(at).map(|_| b.len()),
    }
}

/// 1 つの並びを読む
fn overload(line: &str, at: usize, ps: &[Param], chain: &dyn Fn(usize) -> Result<(), usize>, cmd: &dyn Fn(usize) -> Result<(), usize>) -> Result<(), usize> {
    let b = line.as_bytes();
    let mut i = at;
    let mut far = at;
    for (n, p) in ps.iter().enumerate() {
        let rest_needed = ps[n..].iter().any(|q| !q.optional);
        if skip_ws(b, i) >= b.len() && !rest_needed {
            return Ok(());
        }
        match one(line, i, &p.kind, chain, cmd) {
            Ok(e) => i = e,
            // 省ける欄で、後ろに要る欄があれば飛ばす（summon の spawnPos と facing）
            Err(e) if p.optional && rest_needed => far = far.max(e),
            Err(e) => return Err(e.max(far)),
        }
    }
    i = skip_ws(b, i);
    if i < b.len() { Err(i.max(far)) } else { Ok(()) }
}

/// 並びのどれかに合うか。合わなければ、いちばん先まで読めた所
pub fn any(line: &str, at: usize, ovs: &[Vec<Param>], chain: &dyn Fn(usize) -> Result<(), usize>, cmd: &dyn Fn(usize) -> Result<(), usize>) -> Result<(), usize> {
    let mut far = None;
    // 合わなかった並びで見た数は忘れる
    let before = BIG.with(|b| b.borrow().clone());
    for ps in ovs {
        BIG.with(|b| b.borrow_mut().clone_from(&before));
        match overload(line, at, ps, chain, cmd) {
            Ok(()) => return Ok(()),
            Err(e) => far = Some(far.map_or(e, |f: usize| f.max(e))),
        }
    }
    far.map_or(Ok(()), Err)
}

/// 誤りの位置 → commands.generic.syntax の引数（前 10 文字・その語・後 10 文字）
pub fn params_at(line: &str, at: usize) -> Vec<String> {
    // 名前に入らない記号は、その 1 文字だけを指す
    let end = if matches!(line.as_bytes().get(at), Some(b'/' | b':' | b'<')) { at + 1 } else { lexeme(line, at) };
    vec![super::cmd_parse::syntax_before(&line[..at]), line[at..end].to_string(), super::cmd_parse::syntax_after(&line[end..])]
}
