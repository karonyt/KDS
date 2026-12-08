//! 通信の基本の読み書き。数値は特記なければリトルエンディアン。

#[derive(Debug)]
pub struct DecodeError(pub String);
impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for DecodeError {}
pub type Result<T> = std::result::Result<T, DecodeError>;
fn eof(what: &str) -> DecodeError {
    DecodeError(format!("{what}: 途中で切れている"))
}

#[derive(Default, Clone)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn into_inner(self) -> Vec<u8> {
        self.buf
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn i8(&mut self, v: i8) -> &mut Self {
        self.u8(v as u8)
    }
    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v as u8)
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i16(&mut self, v: i16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn be_i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn varu32(&mut self, mut v: u32) -> &mut Self {
        while v >= 0x80 {
            self.buf.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
        self
    }
    pub fn varu64(&mut self, mut v: u64) -> &mut Self {
        while v >= 0x80 {
            self.buf.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
        self
    }
    pub fn vari32(&mut self, v: i32) -> &mut Self {
        self.varu32(((v << 1) ^ (v >> 31)) as u32)
    }
    pub fn vari64(&mut self, v: i64) -> &mut Self {
        self.varu64(((v << 1) ^ (v >> 63)) as u64)
    }
    pub fn string(&mut self, s: &str) -> &mut Self {
        self.varu32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
        self
    }
    pub fn byte_slice(&mut self, b: &[u8]) -> &mut Self {
        self.varu32(b.len() as u32);
        self.buf.extend_from_slice(b);
        self
    }
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(b);
        self
    }
    pub fn vec3(&mut self, v: [f32; 3]) -> &mut Self {
        self.f32(v[0]).f32(v[1]).f32(v[2])
    }
    pub fn block_pos(&mut self, p: [i32; 3]) -> &mut Self {
        self.vari32(p[0]).vari32(p[1]).vari32(p[2])
    }
    /// 統合版の UUID の並び（後半 8 バイト→前半 8 バイト、それぞれ逆順）。
    pub fn uuid(&mut self, u: [u8; 16]) -> &mut Self {
        let mut b = [0u8; 16];
        b[..8].copy_from_slice(&u[8..]);
        b[8..].copy_from_slice(&u[..8]);
        b.reverse();
        self.bytes(&b)
    }
}

pub struct Reader<'a> {
    pub b: &'a [u8],
    pub off: usize,
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, off: 0 }
    }
    pub fn remaining(&self) -> usize {
        self.b.len() - self.off
    }
    pub fn rest(&mut self) -> &'a [u8] {
        let r = &self.b[self.off..];
        self.off = self.b.len();
        r
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.remaining() < n {
            return Err(eof("bytes"));
        }
        let r = &self.b[self.off..self.off + n];
        self.off += n;
        Ok(r)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn be_i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn i64(&mut self) -> Result<i64> {
        Ok(i64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn varu32(&mut self) -> Result<u32> {
        let mut v: u32 = 0;
        for i in (0..35).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u32) << i;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(DecodeError("varuint32 が長すぎる".into()))
    }
    pub fn varu64(&mut self) -> Result<u64> {
        let mut v: u64 = 0;
        for i in (0..70).step_by(7) {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << i;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(DecodeError("varuint64 が長すぎる".into()))
    }
    pub fn vari32(&mut self) -> Result<i32> {
        let u = self.varu32()?;
        Ok(((u >> 1) as i32) ^ -((u & 1) as i32))
    }
    pub fn vari64(&mut self) -> Result<i64> {
        let u = self.varu64()?;
        Ok(((u >> 1) as i64) ^ -((u & 1) as i64))
    }
    pub fn byte_slice(&mut self) -> Result<&'a [u8]> {
        let n = self.varu32()? as usize;
        self.take(n)
    }
    pub fn string(&mut self) -> Result<String> {
        let b = self.byte_slice()?;
        String::from_utf8(b.to_vec()).map_err(|_| DecodeError("文字列が UTF-8 でない".into()))
    }
    pub fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn block_pos(&mut self) -> Result<[i32; 3]> {
        Ok([self.vari32()?, self.vari32()?, self.vari32()?])
    }
    pub fn uuid(&mut self) -> Result<[u8; 16]> {
        let mut b: [u8; 16] = self.take(16)?.try_into().unwrap();
        b.reverse();
        let mut u = [0u8; 16];
        u[8..].copy_from_slice(&b[..8]);
        u[..8].copy_from_slice(&b[8..]);
        Ok(u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn varints() {
        for v in [0i32, 1, -1, 63, -64, 300, i32::MAX, i32::MIN] {
            let mut w = Writer::new();
            w.vari32(v);
            assert_eq!(Reader::new(&w.buf).vari32().unwrap(), v);
        }
        for v in [0i64, -1, i64::MAX, i64::MIN, 1 << 40] {
            let mut w = Writer::new();
            w.vari64(v);
            assert_eq!(Reader::new(&w.buf).vari64().unwrap(), v);
        }
        let u = *b"0123456789abcdef";
        let mut w = Writer::new();
        w.uuid(u);
        assert_eq!(Reader::new(&w.buf).uuid().unwrap(), u);
    }
}
