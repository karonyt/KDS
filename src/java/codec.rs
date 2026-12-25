//! Java 版の通信の読み書き（VarInt・文字列・位置・NBT（ビッグエンディアン、名前なしの根）・文の部品）。

use std::io;

pub struct W(pub Vec<u8>);

impl Default for W {
    fn default() -> Self {
        Self::new()
    }
}

impl W {
    pub fn new() -> Self {
        W(Vec::with_capacity(64))
    }
    /// パケット番号から始める
    pub fn packet(id: i32) -> Self {
        let mut w = W::new();
        w.varint(id);
        w
    }
    pub fn varint(&mut self, v: i32) -> &mut Self {
        let mut v = v as u32;
        loop {
            if v & !0x7f == 0 {
                self.0.push(v as u8);
                return self;
            }
            self.0.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
    }
    pub fn varlong(&mut self, v: i64) -> &mut Self {
        let mut v = v as u64;
        loop {
            if v & !0x7f == 0 {
                self.0.push(v as u8);
                return self;
            }
            self.0.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn i8(&mut self, v: i8) -> &mut Self {
        self.0.push(v as u8);
        self
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.0.push(v as u8);
        self
    }
    pub fn i16(&mut self, v: i16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn f64(&mut self, v: f64) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    /// 長さ（VarInt）つきのバイト列
    pub fn byte_array(&mut self, b: &[u8]) -> &mut Self {
        self.varint(b.len() as i32);
        self.0.extend_from_slice(b);
        self
    }
    pub fn string(&mut self, s: &str) -> &mut Self {
        self.byte_array(s.as_bytes())
    }
    pub fn uuid(&mut self, u: &[u8; 16]) -> &mut Self {
        self.0.extend_from_slice(u);
        self
    }
    /// ブロックの位置（x 26 ビット・z 26 ビット・y 12 ビット）
    pub fn position(&mut self, p: [i32; 3]) -> &mut Self {
        let v = ((p[0] as i64 & 0x3ff_ffff) << 38) | ((p[2] as i64 & 0x3ff_ffff) << 12) | (p[1] as i64 & 0xfff);
        self.i64(v)
    }
    /// 角度（1 周 = 256）
    pub fn angle(&mut self, deg: f32) -> &mut Self {
        self.u8(((deg / 360.0 * 256.0).round() as i32 & 0xff) as u8)
    }
    /// 文の部品（NBT の文字列タグ。名前なし）
    pub fn text(&mut self, s: &str) -> &mut Self {
        match legacy(s) {
            Nbt::Str(_) => {
                self.u8(8);
                nbt_str(&mut self.0, s);
            }
            n => n.write(&mut self.0),
        }
        self
    }
    pub fn finish(self) -> Vec<u8> {
        self.0
    }
}

pub fn nbt_str(out: &mut Vec<u8>, s: &str) {
    // 修正 UTF-8 ではなく UTF-8 のまま（BMP の外の文字は少ない。クライアントは読める）
    let b = s.as_bytes();
    out.extend_from_slice(&(b.len().min(65535) as u16).to_be_bytes());
    out.extend_from_slice(&b[..b.len().min(65535)]);
}

/// ネットワークの NBT（名前なしの根）。必要なものだけ。
#[derive(Clone, Debug)]
pub enum Nbt {
    Byte(i8),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Str(String),
    List(Vec<Nbt>),
    Compound(Vec<(String, Nbt)>),
}

impl Nbt {
    fn tag(&self) -> u8 {
        match self {
            Nbt::Byte(_) => 1,
            Nbt::Int(_) => 3,
            Nbt::Long(_) => 4,
            Nbt::Float(_) => 5,
            Nbt::Double(_) => 6,
            Nbt::Str(_) => 8,
            Nbt::List(_) => 9,
            Nbt::Compound(_) => 10,
        }
    }
    fn payload(&self, out: &mut Vec<u8>) {
        match self {
            Nbt::Byte(v) => out.push(*v as u8),
            Nbt::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
            Nbt::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
            Nbt::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
            Nbt::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
            Nbt::Str(s) => nbt_str(out, s),
            Nbt::List(l) => {
                out.push(l.first().map(|x| x.tag()).unwrap_or(0));
                out.extend_from_slice(&(l.len() as i32).to_be_bytes());
                for x in l {
                    x.payload(out);
                }
            }
            Nbt::Compound(c) => {
                for (k, v) in c {
                    out.push(v.tag());
                    nbt_str(out, k);
                    v.payload(out);
                }
                out.push(0);
            }
        }
    }
    /// 名前なしの根（タグの番号 + 中身）
    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(self.tag());
        self.payload(out);
    }
}

/// 統合版だけの色（§g〜§v。Java の § では出ない。§m・§n も統合版では色で、取り消し線・下線ではない）
fn bedrock_colour(c: char) -> Option<&'static str> {
    Some(match c {
        'g' => "#DDD605",
        'h' => "#E3D4D1",
        'i' => "#CECACA",
        'j' => "#443A3B",
        'm' => "#971607",
        'n' => "#B4684D",
        'p' => "#DEB12D",
        'q' => "#47A036",
        's' => "#2CBAA8",
        't' => "#21497B",
        'u' => "#9A5CC6",
        'v' => "#EB7114",
        _ => return None,
    })
}

/// 統合版の § つきの文 → Java の文の部品。統合版だけの色があるときは、そこで区切って色（#RRGGBB）を付けた部品を並べる。
/// 無ければ文字列のまま（Java の § はクライアントがそのまま読む）。12/7 実機: §p・§q・§s などが Java で効かなかった
pub fn legacy(s: &str) -> Nbt {
    let chars: Vec<char> = s.chars().collect();
    if !chars.windows(2).any(|w| w[0] == '§' && bedrock_colour(w[1]).is_some()) {
        return Nbt::Str(s.to_string());
    }
    let mut parts: Vec<Nbt> = vec![];
    let mut cur = String::new();
    let mut colour: Option<&str> = None;
    // 統合版の色で区切ったあとも続く太字・斜体など（Java の § の書式は次の部品へ持ち越さないので付け直す）
    let mut fmt = String::new();
    let flush = |parts: &mut Vec<Nbt>, cur: &mut String, colour: Option<&str>| {
        if cur.is_empty() {
            return;
        }
        let mut c = vec![("text".to_string(), Nbt::Str(std::mem::take(cur)))];
        if let Some(col) = colour {
            c.push(("color".into(), Nbt::Str(col.into())));
        }
        parts.push(Nbt::Compound(c));
    };
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '§' && i + 1 < chars.len() {
            let k = chars[i + 1];
            // 統合版では色を変えても太字などは続く（Java は色で書式が消えるので付け直す）
            if let Some(col) = bedrock_colour(k) {
                flush(&mut parts, &mut cur, colour);
                colour = Some(col);
                i += 2;
                continue;
            }
            match k {
                '0'..='9' | 'a'..='f' | 'A'..='F' => {
                    flush(&mut parts, &mut cur, colour);
                    colour = None;
                    cur.push('§');
                    cur.push(k);
                    cur.push_str(&fmt);
                }
                'r' => {
                    flush(&mut parts, &mut cur, colour);
                    colour = None;
                    fmt.clear();
                }
                'k' | 'l' | 'o' => {
                    fmt.push('§');
                    fmt.push(k);
                    cur.push('§');
                    cur.push(k);
                }
                _ => {
                    cur.push('§');
                    cur.push(k);
                }
            }
            i += 2;
            continue;
        }
        if cur.is_empty() && !fmt.is_empty() {
            cur.push_str(&fmt);
        }
        cur.push(chars[i]);
        i += 1;
    }
    flush(&mut parts, &mut cur, colour);
    Nbt::Compound(vec![("text".to_string(), Nbt::Str(String::new())), ("extra".to_string(), Nbt::List(parts))])
}

/// 翻訳つきの文（{"translate": key, "with": [...]}）
pub fn translate(key: &str, with: &[String]) -> Nbt {
    let mut c = vec![("translate".to_string(), Nbt::Str(key.into()))];
    if !with.is_empty() {
        c.push(("with".into(), Nbt::List(with.iter().map(|s| Nbt::Str(s.clone())).collect())));
    }
    Nbt::Compound(c)
}

pub struct R<'a> {
    pub b: &'a [u8],
    pub off: usize,
}

fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "短い")
}

impl<'a> R<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        R { b, off: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.b.len() - self.off
    }
    pub fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(eof());
        }
        let s = &self.b[self.off..self.off + n];
        self.off += n;
        Ok(s)
    }
    pub fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> io::Result<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn i16(&mut self) -> io::Result<i16> {
        Ok(i16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i64(&mut self) -> io::Result<i64> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn f64(&mut self) -> io::Result<f64> {
        Ok(f64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn varint(&mut self) -> io::Result<i32> {
        let mut v: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(v as i32);
            }
        }
        Err(io::Error::new(io::ErrorKind::InvalidData, "VarInt が長すぎる"))
    }
    /// Vec3 の低精度の形（26.3 の net.minecraft.network.LpVec3.read。書く方は fx.rs の lp_vec3）
    pub fn lp_vec3(&mut self) -> io::Result<[f32; 3]> {
        let lo = self.u8()? as u64;
        if lo == 0 {
            return Ok([0.0; 3]);
        }
        let mid = self.u8()? as u64;
        let b = ((self.i32()? as u32 as u64) << 16) | (mid << 8) | lo;
        let mut scale = lo & 3;
        if lo & 4 != 0 {
            scale |= (self.varint()? as u32 as u64) << 2;
        }
        let un = |v: u64| ((((v & 0x7fff) as f64).min(32766.0) * 2.0 / 32766.0 - 1.0) * scale as f64) as f32;
        Ok([un(b >> 3), un(b >> 18), un(b >> 33)])
    }
    pub fn varlong(&mut self) -> io::Result<i64> {
        let mut v: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(v as i64);
            }
        }
        Err(io::Error::new(io::ErrorKind::InvalidData, "VarLong が長すぎる"))
    }
    pub fn byte_array(&mut self) -> io::Result<&'a [u8]> {
        let n = self.varint()?;
        if n < 0 || n as usize > 1 << 21 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "長さがおかしい"));
        }
        self.take(n as usize)
    }
    pub fn string(&mut self) -> io::Result<String> {
        Ok(String::from_utf8_lossy(self.byte_array()?).into_owned())
    }
    pub fn uuid(&mut self) -> io::Result<[u8; 16]> {
        Ok(self.take(16)?.try_into().unwrap())
    }
    pub fn position(&mut self) -> io::Result<[i32; 3]> {
        let v = self.i64()?;
        Ok([(v >> 38) as i32, ((v << 52) >> 52) as i32, ((v << 26) >> 38) as i32])
    }
}

/// VarInt の大きさ（バイト数）
pub fn varint_len(v: i32) -> usize {
    let v = v as u32;
    match v {
        0..=0x7f => 1,
        0x80..=0x3fff => 2,
        0x4000..=0x1f_ffff => 3,
        0x20_0000..=0xfff_ffff => 4,
        _ => 5,
    }
}

/// オフラインの UUID（"OfflinePlayer:<名前>" の MD5 を版 3 にしたもの。Java の UUID.nameUUIDFromBytes と同じ）
pub fn offline_uuid(name: &str) -> [u8; 16] {
    use md5::Digest;
    let mut h: [u8; 16] = md5::Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    h[6] = (h[6] & 0x0f) | 0x30;
    h[8] = (h[8] & 0x3f) | 0x80;
    h
}

pub fn uuid_hex(u: &[u8; 16]) -> String {
    u.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn uuid_dashed(u: &[u8; 16]) -> String {
    let h = uuid_hex(u);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

pub fn parse_uuid(s: &str) -> Option<[u8; 16]> {
    let h: String = s.chars().filter(|c| *c != '-').collect();
    if h.len() != 32 {
        return None;
    }
    let mut u = [0u8; 16];
    for i in 0..16 {
        u[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(u)
}

/// Mojang の serverId のハッシュ（SHA-1 を符号つきの 16 進にしたもの）
pub fn server_hash(parts: &[&[u8]]) -> String {
    use sha1::Digest;
    let mut h = sha1::Sha1::new();
    for p in parts {
        h.update(p);
    }
    let mut d: [u8; 20] = h.finalize().into();
    let neg = d[0] & 0x80 != 0;
    if neg {
        // 2 の補数
        let mut carry = true;
        for b in d.iter_mut().rev() {
            *b = !*b;
            if carry {
                let (v, c) = b.overflowing_add(1);
                *b = v;
                carry = c;
            }
        }
    }
    let s: String = d.iter().map(|b| format!("{b:02x}")).collect();
    let s = s.trim_start_matches('0');
    format!("{}{}", if neg { "-" } else { "" }, if s.is_empty() { "0" } else { s })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn varint_roundtrip() {
        for v in [0, 1, 127, 128, 255, 25565, 2097151, i32::MAX, -1, i32::MIN] {
            let mut w = W::new();
            w.varint(v);
            assert_eq!(w.0.len(), varint_len(v));
            assert_eq!(R::new(&w.0).varint().unwrap(), v);
        }
    }
    #[test]
    fn position_roundtrip() {
        for p in [[0, 0, 0], [-1, -64, -1], [30000000 - 1, 319, -30000000], [18357644, 831, -20882616]] {
            let mut w = W::new();
            w.position(p);
            assert_eq!(R::new(&w.0).position().unwrap(), p);
        }
    }
    #[test]
    fn mojang_hash() {
        // wiki.vg（Protocol Encryption）の例
        assert_eq!(server_hash(&[b"Notch"]), "4ed1f46bbe04bc756bcb17c0c7ce3e4632f06a48");
        assert_eq!(server_hash(&[b"jeb_"]), "-7c9d5b0044c130109a5d7b5fb5c317c02b4e28c1");
        assert_eq!(server_hash(&[b"simon"]), "88e16a1019277b15d58faf0541e11910eb756f6");
    }
    #[test]
    fn offline() {
        // 版 3・RFC 4122 の印
        let u = offline_uuid("Steve");
        assert_eq!(u[6] >> 4, 3);
        assert_eq!(u[8] >> 6, 2);
    }
}

#[cfg(test)]
mod legacy_tests {
    use super::*;
    #[test]
    fn bedrock_colours() {
        assert!(matches!(legacy("§aふつう"), Nbt::Str(_)));
        let Nbt::Compound(c) = legacy("§l太§p金§rふつう") else { panic!() };
        let Nbt::List(parts) = &c[1].1 else { panic!() };
        assert_eq!(parts.len(), 3);
        let Nbt::Compound(p1) = &parts[1] else { panic!() };
        assert!(matches!(&p1[0].1, Nbt::Str(t) if t == "§l金"));
        assert!(matches!(&p1[1].1, Nbt::Str(t) if t == "#DEB12D"));
    }
}
