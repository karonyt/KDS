//! NBT。ディスク用（LittleEndian）と通信用（NetworkLittleEndian: 長さと int/long が varint）。

use super::io::{DecodeError, Reader, Result, Writer};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Enc {
    LittleEndian,
    Network,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(String),
    /// 中身の型（空のときに使う）と中身。
    List(u8, Vec<Value>),
    Compound(Compound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

/// 入れた順を保つ Compound。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound(pub Vec<(String, Value)>);

impl Compound {
    pub fn new() -> Self {
        Self(vec![])
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn insert(&mut self, k: impl Into<String>, v: Value) -> &mut Self {
        let k = k.into();
        if let Some(e) = self.0.iter_mut().find(|(n, _)| *n == k) {
            e.1 = v;
        } else {
            self.0.push((k, v));
        }
        self
    }
    pub fn with(mut self, k: impl Into<String>, v: Value) -> Self {
        self.insert(k, v);
        self
    }
    pub fn str(&self, k: &str) -> Option<&str> {
        match self.get(k) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }
    pub fn int(&self, k: &str) -> Option<i64> {
        match self.get(k)? {
            Value::Byte(v) => Some(*v as i64),
            Value::Short(v) => Some(*v as i64),
            Value::Int(v) => Some(*v as i64),
            Value::Long(v) => Some(*v),
            _ => None,
        }
    }
    pub fn compound(&self, k: &str) -> Option<&Compound> {
        match self.get(k) {
            Some(Value::Compound(c)) => Some(c),
            _ => None,
        }
    }
}

impl Value {
    pub fn tag(&self) -> u8 {
        match self {
            Value::Byte(_) => 1,
            Value::Short(_) => 2,
            Value::Int(_) => 3,
            Value::Long(_) => 4,
            Value::Float(_) => 5,
            Value::Double(_) => 6,
            Value::ByteArray(_) => 7,
            Value::String(_) => 8,
            Value::List(..) => 9,
            Value::Compound(_) => 10,
            Value::IntArray(_) => 11,
            Value::LongArray(_) => 12,
        }
    }
}

fn w_len(w: &mut Writer, e: Enc, n: usize) {
    match e {
        Enc::LittleEndian => {
            w.i32(n as i32);
        }
        Enc::Network => {
            w.vari32(n as i32);
        }
    }
}
/// LittleEndian の文字列の長さは u16（65535 バイトまで）。12/13 Earth: 大きいバックパックの karo_dp（10 万字）を
/// `as u16` で切り詰めて書き、プレイヤーの .dat が読めなくなった（#1537）。長い文字列の値は LONG_STR_KEY の
/// Compound（中身は LONG_STR_CHUNK バイトまでの文字列の List）で書き、読むときに 1 本へ戻す（呼ぶ側からは見えない）。
pub const LONG_STR_KEY: &str = "__karo_long_str";
const LE_STR_MAX: usize = u16::MAX as usize;
const LONG_STR_CHUNK: usize = 32767;

fn is_long(e: Enc, v: &Value) -> bool {
    matches!((e, v), (Enc::LittleEndian, Value::String(s)) if s.len() > LE_STR_MAX)
}

/// 書くときのタグ（LittleEndian の長い文字列は Compound で書く）
fn wire_tag(e: Enc, v: &Value) -> u8 {
    if is_long(e, v) { 10 } else { v.tag() }
}

/// 文字の切れ目で LONG_STR_CHUNK バイトまでに分ける
fn split_chunks(s: &str) -> Vec<Value> {
    let mut out = vec![];
    let mut rest = s;
    while !rest.is_empty() {
        let mut n = rest.len().min(LONG_STR_CHUNK);
        while !rest.is_char_boundary(n) {
            n -= 1;
        }
        out.push(Value::String(rest[..n].to_string()));
        rest = &rest[n..];
    }
    out
}

fn w_long_str(w: &mut Writer, e: Enc, s: &str) {
    let chunks = split_chunks(s);
    w.u8(9);
    w_str(w, e, LONG_STR_KEY);
    w.u8(8);
    w_len(w, e, chunks.len());
    for c in &chunks {
        write_payload(w, e, c);
    }
    w.u8(0);
}

/// LONG_STR_KEY だけを持つ Compound（文字列の List）なら 1 本の文字列に戻す
fn unwrap_long_str(c: &Compound) -> Option<String> {
    match c.0.as_slice() {
        [(k, Value::List(_, items))] if k == LONG_STR_KEY => {
            let mut s = String::new();
            for i in items {
                match i {
                    Value::String(x) => s.push_str(x),
                    _ => return None,
                }
            }
            Some(s)
        }
        _ => None,
    }
}

fn w_str(w: &mut Writer, e: Enc, s: &str) {
    match e {
        Enc::LittleEndian => {
            // 名前など、値でない文字列が長すぎるとき（ふつうは無い）: 壊れた長さを書かず、文字の切れ目で切る
            let mut n = s.len().min(LE_STR_MAX);
            while !s.is_char_boundary(n) {
                n -= 1;
            }
            if n < s.len() {
                eprintln!("nbt: 名前が {} バイトで長すぎるので {} バイトに切った", s.len(), n);
            }
            w.u16(n as u16);
            w.bytes(&s.as_bytes()[..n]);
        }
        Enc::Network => {
            w.string(s);
        }
    }
}
fn w_int(w: &mut Writer, e: Enc, v: i32) {
    match e {
        Enc::LittleEndian => w.i32(v),
        Enc::Network => w.vari32(v),
    };
}
fn w_long(w: &mut Writer, e: Enc, v: i64) {
    match e {
        Enc::LittleEndian => w.i64(v),
        Enc::Network => w.vari64(v),
    };
}

pub fn write_payload(w: &mut Writer, e: Enc, v: &Value) {
    match v {
        Value::Byte(x) => {
            w.i8(*x);
        }
        Value::Short(x) => {
            w.i16(*x);
        }
        Value::Int(x) => w_int(w, e, *x),
        Value::Long(x) => w_long(w, e, *x),
        Value::Float(x) => {
            w.f32(*x);
        }
        Value::Double(x) => {
            w.bytes(&x.to_le_bytes());
        }
        Value::ByteArray(b) => {
            w_len(w, e, b.len());
            w.bytes(b);
        }
        Value::String(s) if is_long(e, v) => w_long_str(w, e, s),
        Value::String(s) => w_str(w, e, s),
        Value::List(t, items) => {
            // 文字列の List に長い物が 1 つでもあれば、全部を LONG_STR_KEY の Compound で書く（List の型は 1 つ）
            if e == Enc::LittleEndian && items.iter().any(|i| is_long(e, i)) {
                w.u8(10);
                w_len(w, e, items.len());
                for i in items {
                    match i {
                        Value::String(s) => w_long_str(w, e, s),
                        other => write_payload(w, e, other),
                    }
                }
                return;
            }
            let t = items.first().map(|i| i.tag()).unwrap_or(*t);
            w.u8(t);
            w_len(w, e, items.len());
            for i in items {
                write_payload(w, e, i);
            }
        }
        Value::Compound(c) => {
            for (k, v) in &c.0 {
                w.u8(wire_tag(e, v));
                w_str(w, e, k);
                write_payload(w, e, v);
            }
            w.u8(0);
        }
        Value::IntArray(a) => {
            w_len(w, e, a.len());
            for x in a {
                w_int(w, e, *x);
            }
        }
        Value::LongArray(a) => {
            w_len(w, e, a.len());
            for x in a {
                w_long(w, e, *x);
            }
        }
    }
}

/// 名前つきの根（ふつうは名前 "" の Compound）を書く。
pub fn write_root(w: &mut Writer, e: Enc, name: &str, v: &Value) {
    w.u8(wire_tag(e, v));
    w_str(w, e, name);
    write_payload(w, e, v);
}

pub fn to_bytes(e: Enc, c: &Compound) -> Vec<u8> {
    let mut w = Writer::new();
    write_root(&mut w, e, "", &Value::Compound(c.clone()));
    w.into_inner()
}

fn r_len(r: &mut Reader, e: Enc) -> Result<usize> {
    let n = match e {
        Enc::LittleEndian => r.i32()?,
        Enc::Network => r.vari32()?,
    };
    if n < 0 || n as usize > r.remaining().max(1) * 8 + 16 {
        return Err(DecodeError(format!("nbt: 長さがおかしい {n}")));
    }
    Ok(n as usize)
}
fn r_str(r: &mut Reader, e: Enc) -> Result<String> {
    let n = match e {
        Enc::LittleEndian => r.u16()? as usize,
        Enc::Network => r.varu32()? as usize,
    };
    let b = r.take(n)?;
    Ok(String::from_utf8_lossy(b).into_owned())
}

const MAX_DEPTH: usize = 512;

pub fn read_payload(r: &mut Reader, e: Enc, tag: u8, depth: usize) -> Result<Value> {
    if depth > MAX_DEPTH {
        return Err(DecodeError("nbt: 深すぎる".into()));
    }
    Ok(match tag {
        1 => Value::Byte(r.u8()? as i8),
        2 => Value::Short(r.i16()?),
        3 => Value::Int(match e {
            Enc::LittleEndian => r.i32()?,
            Enc::Network => r.vari32()?,
        }),
        4 => Value::Long(match e {
            Enc::LittleEndian => r.i64()?,
            Enc::Network => r.vari64()?,
        }),
        5 => Value::Float(r.f32()?),
        6 => Value::Double(f64::from_le_bytes(r.take(8)?.try_into().unwrap())),
        7 => {
            let n = r_len(r, e)?;
            Value::ByteArray(r.take(n)?.to_vec())
        }
        8 => Value::String(r_str(r, e)?),
        9 => {
            let t = r.u8()?;
            let n = r_len(r, e)?;
            let mut items = Vec::with_capacity(n.min(4096));
            for _ in 0..n {
                items.push(read_payload(r, e, t, depth + 1)?);
            }
            // 長い文字列を Compound で書いた List（w_long_str）→ 文字列の List に戻す
            if t == 10 && !items.is_empty() && items.iter().all(|i| matches!(i, Value::String(_))) {
                return Ok(Value::List(8, items));
            }
            Value::List(t, items)
        }
        10 => {
            let mut c = Compound::new();
            loop {
                let t = r.u8()?;
                if t == 0 {
                    break;
                }
                let k = r_str(r, e)?;
                let v = read_payload(r, e, t, depth + 1)?;
                c.0.push((k, v));
            }
            match unwrap_long_str(&c) {
                Some(s) => Value::String(s),
                None => Value::Compound(c),
            }
        }
        11 => {
            let n = r_len(r, e)?;
            let mut a = Vec::with_capacity(n.min(4096));
            for _ in 0..n {
                a.push(match e {
                    Enc::LittleEndian => r.i32()?,
                    Enc::Network => r.vari32()?,
                });
            }
            Value::IntArray(a)
        }
        12 => {
            let n = r_len(r, e)?;
            let mut a = Vec::with_capacity(n.min(4096));
            for _ in 0..n {
                a.push(match e {
                    Enc::LittleEndian => r.i64()?,
                    Enc::Network => r.vari64()?,
                });
            }
            Value::LongArray(a)
        }
        t => return Err(DecodeError(format!("nbt: 不明なタグ {t}"))),
    })
}

/// 根を 1 つ読む。名前と値を返す。
pub fn read_root(r: &mut Reader, e: Enc) -> Result<(String, Value)> {
    let t = r.u8()?;
    if t == 0 {
        return Err(DecodeError("nbt: 根が End".into()));
    }
    let name = r_str(r, e)?;
    Ok((name, read_payload(r, e, t, 0)?))
}

/// 根の Compound を読む。
pub fn read_compound(r: &mut Reader, e: Enc) -> Result<Compound> {
    match read_root(r, e)?.1 {
        Value::Compound(c) => Ok(c),
        _ => Err(DecodeError("nbt: 根が Compound でない".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 12/13 Earth #1537: 65535 バイトを超える文字列（大きいバックパックの karo_dp）を書いても読める・同じ値に戻る
    #[test]
    fn long_string_roundtrip() {
        let long: String = "あいうえおabc\\\"".repeat(12000); // 約 22 万バイト・文字の切れ目が 32767 にそろわない
        assert!(long.len() > 65535);
        let mut inner = Compound::new();
        inner.insert("karo_dp", Value::String(long.clone()));
        inner.insert("short", Value::String("x".into()));
        let mut c = Compound::new();
        c.insert("tag", Value::Compound(inner));
        c.insert("list", Value::List(8, vec![Value::String("a".into()), Value::String(long.clone()), Value::String(String::new())]));
        c.insert("after", Value::Int(7));
        let b = to_bytes(Enc::LittleEndian, &c);
        let back = read_compound(&mut Reader::new(&b), Enc::LittleEndian).expect("読める");
        assert_eq!(back, c);
        // 短い文字列だけなら今までと同じバイト列
        let mut d = Compound::new();
        d.insert("s", Value::String("abc".into()));
        let b = to_bytes(Enc::LittleEndian, &d);
        assert_eq!(b, [10, 0, 0, 8, 1, 0, b's', 3, 0, b'a', b'b', b'c', 0]);
        // Network はそのまま（varint の長さ）
        let n = to_bytes(Enc::Network, &c);
        assert_eq!(read_compound(&mut Reader::new(&n), Enc::Network).unwrap(), c);
    }
    #[test]
    fn roundtrip() {
        let c = Compound::new()
            .with("name", Value::String("minecraft:stone".into()))
            .with("i", Value::Int(-5))
            .with("l", Value::List(3, vec![Value::Int(1), Value::Int(2)]))
            .with("n", Value::Compound(Compound::new().with("b", Value::Byte(1))));
        for e in [Enc::LittleEndian, Enc::Network] {
            let b = to_bytes(e, &c);
            let back = read_compound(&mut Reader::new(&b), e).unwrap();
            assert_eq!(back, c);
        }
    }
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::List(_, x), Value::List(_, y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Compound(x), Value::Compound(y)) => same_compound(x, y),
        // 数は型が違っても値が同じなら同じ（BDS は Byte、KDS は Int で持つことがある）
        (Value::Byte(_) | Value::Short(_) | Value::Int(_) | Value::Long(_), Value::Byte(_) | Value::Short(_) | Value::Int(_) | Value::Long(_)) => {
            let n = |v: &Value| match v {
                Value::Byte(v) => *v as i64,
                Value::Short(v) => *v as i64,
                Value::Int(v) => *v as i64,
                Value::Long(v) => *v,
                _ => 0,
            };
            n(a) == n(b)
        }
        // 小数も型（Float・Double）が違っても値が同じなら同じ。整数と小数でも 1 と 1.0 は同じ（サーバーごとに作った品が重ならなかった。12/16 ガラムマサラ）
        (Value::Byte(_) | Value::Short(_) | Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Double(_), Value::Byte(_) | Value::Short(_) | Value::Int(_) | Value::Long(_) | Value::Float(_) | Value::Double(_)) => {
            let n = |v: &Value| match v {
                Value::Byte(v) => *v as f64,
                Value::Short(v) => *v as f64,
                Value::Int(v) => *v as f64,
                Value::Long(v) => *v as f64,
                Value::Float(v) => *v as f64,
                Value::Double(v) => *v,
                _ => f64::NAN,
            };
            let (x, y) = (n(a), n(b));
            x == y || (x as f32 == y as f32)
        }
        _ => a == b,
    }
}

/// キーの順番によらず比べる（BDS の保存はキーが並べ替えられている）。
pub fn same_compound(a: &Compound, b: &Compound) -> bool {
    a.0.len() == b.0.len() && a.0.iter().all(|(k, v)| b.get(k).is_some_and(|w| same_value(v, w)))
}

/// same_compound と同じだが、skip が true を返すキー（いちばん上の段だけ）は無いものとして比べる。
pub fn same_compound_except(a: &Compound, b: &Compound, skip: impl Fn(&str) -> bool) -> bool {
    let n = |c: &Compound| c.0.iter().filter(|(k, _)| !skip(k)).count();
    n(a) == n(b) && a.0.iter().filter(|(k, _)| !skip(k)).all(|(k, v)| b.get(k).is_some_and(|w| same_value(v, w)))
}

/// アイテムの NBT が同じか（重ねられるか）。無しと空の compound は同じ・空のリストは型によらず同じ・キーの順番は見ない。
/// BDS の保存は tag: {} や空リストの型・キー順が KDS で作った物と違い、重ならなかった（12/14 サトウキビ・花火）。
pub fn same_item_nbt(a: &Option<Compound>, b: &Option<Compound>) -> bool {
    let empty = Compound::new();
    same_compound(a.as_ref().unwrap_or(&empty), b.as_ref().unwrap_or(&empty))
}

#[cfg(test)]
mod same_nbt_tests {
    use super::*;
    #[test]
    fn bds_vs_kds() {
        let kds = Some(Compound::new().with("Fireworks", Value::Compound(Compound::new().with("Explosions", Value::List(10, vec![])).with("Flight", Value::Byte(1)))));
        let bds = Some(Compound::new().with("Fireworks", Value::Compound(Compound::new().with("Flight", Value::Byte(1)).with("Explosions", Value::List(1, vec![])))));
        assert!(same_item_nbt(&kds, &bds));
        assert!(same_item_nbt(&None, &Some(Compound::new())));
        assert!(!same_item_nbt(&None, &kds));
    }
}
