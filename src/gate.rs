//! 入口（karo-gate）と本体（karo-server）のあいだのやりとり。
//!
//! 入口はプレイヤーとの接続（NetherNet・RakNet の ping）だけを持ち、本体を入れ替えても切らない。
//! 本体は Unix ソケット（KARO_GATE=<パス>）で入口につなぐ。
//!
//! 枠: u32 LE 長さ（以下の全部）・u8 種類・u64 LE 接続番号・中身
//!
//! 入口 → 本体
//!   1 Connected  中身: 相手のアドレス（文字列）\0 接続の鍵（無ければ空）
//!   2 Packet     中身: 届いたバッチ（そのまま）
//!   3 Closed     中身: 理由
//!   4 Resume     中身: 前の本体が預けた引き継ぎ（Stash）。新しい本体はこの人を続きから扱う
//!   5 Queued     中身: u64 LE 送り待ちのバイト数（変わったときだけ、0.25 秒ごと）
//! 本体 → 入口
//!   10 Send       中身: 送るバッチ
//!   11 Disconnect
//!   12 Stash      中身: 引き継ぎ（本体の入れ替えのときに新しい本体へ渡す）
//!   13 Status     接続番号 0・中身: NetherNet の状態 JSON \0 RakNet の MOTD
//!   14 Detach     接続番号 0。本体がいなくなる（接続は切らずに待つ）

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
/// Windows 版は入口（karo-gate）を持たない。つなごうとするとエラーになる
#[cfg(not(unix))]
pub struct UnixStream;
#[cfg(not(unix))]
impl UnixStream {
    fn connect(_: &str) -> io::Result<Self> {
        Err(io::Error::other("Windows では入口（karo-gate）は使えない"))
    }
    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self)
    }
}
#[cfg(not(unix))]
impl Read for UnixStream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}
#[cfg(not(unix))]
impl Write for UnixStream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
use std::sync::mpsc;

pub const CONNECTED: u8 = 1;
pub const PACKET: u8 = 2;
pub const CLOSED: u8 = 3;
pub const RESUME: u8 = 4;
pub const QUEUED: u8 = 5;
pub const SEND: u8 = 10;
pub const DISCONNECT: u8 = 11;
pub const STASH: u8 = 12;
pub const STATUS: u8 = 13;
pub const DETACH: u8 = 14;

/// 1 つの枠を書く。
pub fn write_frame(w: &mut impl Write, kind: u8, conn: u64, body: &[u8]) -> io::Result<()> {
    let len = 1 + 8 + body.len();
    let mut head = Vec::with_capacity(13);
    head.extend_from_slice(&(len as u32).to_le_bytes());
    head.push(kind);
    head.extend_from_slice(&conn.to_le_bytes());
    w.write_all(&head)?;
    w.write_all(body)
}

/// 1 つの枠を読む。
pub fn read_frame(r: &mut impl Read) -> io::Result<(u8, u64, Vec<u8>)> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if !(9..=64 << 20).contains(&len) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("gate: 枠の長さがおかしい {len}")));
    }
    let mut b = vec![0u8; len];
    r.read_exact(&mut b)?;
    let kind = b[0];
    let conn = u64::from_le_bytes(b[1..9].try_into().unwrap());
    b.drain(..9);
    Ok((kind, conn, b))
}

/// 本体の側: 入口につないで、届いた枠を別スレッドで読む。
pub struct GateClient {
    w: io::BufWriter<UnixStream>,
    pub rx: mpsc::Receiver<(u8, u64, Vec<u8>)>,
}

impl GateClient {
    pub fn connect(path: &str) -> io::Result<Self> {
        let s = UnixStream::connect(path)?;
        let mut r = s.try_clone()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || loop {
            match read_frame(&mut r) {
                Ok(f) => {
                    if tx.send(f).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    eprintln!("gate: 入口との接続が切れた: {e}");
                    let _ = tx.send((0, 0, vec![]));
                    return;
                }
            }
        });
        Ok(Self { w: io::BufWriter::with_capacity(1 << 16, s), rx })
    }

    pub fn send(&mut self, kind: u8, conn: u64, body: &[u8]) {
        if let Err(e) = write_frame(&mut self.w, kind, conn, body) {
            eprintln!("gate: 書けない: {e}");
        }
    }

    pub fn flush(&mut self) {
        let _ = self.w.flush();
    }
}

/// 引き継ぎ（本体を入れ替えるときに、つながっている人ごとに入口へ預ける）。
#[derive(Debug, Clone)]
pub struct Stash {
    pub compression: bool,
    pub threshold: u32,
    pub runtime_id: u64,
    pub uuid: [u8; 16],
    pub chunk_radius: i32,
    /// Login パケットの connection_request（本人・スキン。新しい本体が読み直す）
    pub login: Vec<u8>,
    /// 接続の鍵（NetherNet の offer にあったもの）
    pub transport_key: Option<String>,
    /// 入ったときに送ったアイテム・ブロックの一覧のハッシュ（変わっていたら入り直しが要る。0 = 分からない）
    pub catalog: u64,
    /// 相手の protocol（26.70 の人は送る前に形を直す。0 = 分からない＝KDS の表の版。12/9 に後ろへ足した）
    pub proto: i32,
}

const STASH_MAGIC: &[u8; 4] = b"KST1";

impl Stash {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(64 + self.login.len());
        b.extend_from_slice(STASH_MAGIC);
        b.push(self.compression as u8);
        b.extend_from_slice(&self.threshold.to_le_bytes());
        b.extend_from_slice(&self.runtime_id.to_le_bytes());
        b.extend_from_slice(&self.uuid);
        b.extend_from_slice(&self.chunk_radius.to_le_bytes());
        let key = self.transport_key.clone().unwrap_or_default();
        b.extend_from_slice(&(key.len() as u32).to_le_bytes());
        b.extend_from_slice(key.as_bytes());
        b.extend_from_slice(&(self.login.len() as u32).to_le_bytes());
        b.extend_from_slice(&self.login);
        b.extend_from_slice(&self.catalog.to_le_bytes());
        b.extend_from_slice(&self.proto.to_le_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < 4 + 1 + 4 + 8 + 16 + 4 + 4 || &b[..4] != STASH_MAGIC {
            return None;
        }
        let mut o = 4;
        let take = |o: &mut usize, n: usize| -> Option<&[u8]> {
            let s = b.get(*o..*o + n)?;
            *o += n;
            Some(s)
        };
        let compression = take(&mut o, 1)?[0] != 0;
        let threshold = u32::from_le_bytes(take(&mut o, 4)?.try_into().ok()?);
        let runtime_id = u64::from_le_bytes(take(&mut o, 8)?.try_into().ok()?);
        let uuid: [u8; 16] = take(&mut o, 16)?.try_into().ok()?;
        let chunk_radius = i32::from_le_bytes(take(&mut o, 4)?.try_into().ok()?);
        let kl = u32::from_le_bytes(take(&mut o, 4)?.try_into().ok()?) as usize;
        let key = String::from_utf8(take(&mut o, kl)?.to_vec()).ok()?;
        let ll = u32::from_le_bytes(take(&mut o, 4)?.try_into().ok()?) as usize;
        let login = take(&mut o, ll)?.to_vec();
        let catalog = take(&mut o, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
        let proto = take(&mut o, 4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
        Some(Self { compression, threshold, runtime_id, uuid, chunk_radius, login, transport_key: (!key.is_empty()).then_some(key), catalog, proto })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stash_round_trip() {
        let s = Stash { compression: true, threshold: 256, runtime_id: 42, uuid: [7; 16], chunk_radius: 12, login: vec![1, 2, 3], transport_key: Some("k".into()), catalog: 5, proto: 2259 };
        let d = Stash::decode(&s.encode()).unwrap();
        assert_eq!((d.runtime_id, d.chunk_radius, d.login, d.transport_key, d.proto), (42, 12, vec![1, 2, 3], Some("k".into()), 2259));
    }

    #[test]
    fn frame_round_trip() {
        let mut b = vec![];
        write_frame(&mut b, PACKET, 9, b"abc").unwrap();
        let (k, c, body) = read_frame(&mut &b[..]).unwrap();
        assert_eq!((k, c, body.as_slice()), (PACKET, 9, &b"abc"[..]));
    }
}
