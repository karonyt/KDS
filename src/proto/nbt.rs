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
fn w_str(w: &mut Writer, e: Enc, s: &str) {
    match e {
        Enc::LittleEndian => {
            w.u16(s.len() as u16);
            w.bytes(s.as_bytes());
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
        Value::String(s) => w_str(w, e, s),
        Value::List(t, items) => {
            let t = items.first().map(|i| i.tag()).unwrap_or(*t);
            w.u8(t);
            w_len(w, e, items.len());
            for i in items {
                write_payload(w, e, i);
            }
        }
        Value::Compound(c) => {
            for (k, v) in &c.0 {
                w.u8(v.tag());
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
    w.u8(v.tag());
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
            Value::Compound(c)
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
