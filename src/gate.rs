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
//!   6 Cores      接続番号 0・中身: 入口が持つ本体の一覧（1 行 1 つ「名前\t一覧のハッシュ\t動いているか\t自分か」）。変わるたび
//! 本体 → 入口
//!   10 Send       中身: 送るバッチ
//!   11 Disconnect
//!   12 Stash      中身: 引き継ぎ（本体の入れ替えのときに新しい本体へ渡す）
//!   13 Status     接続番号 0・中身: NetherNet の状態 JSON \0 RakNet の MOTD
//!   14 Detach     接続番号 0。本体がいなくなる（接続は切らずに待つ）
//!   15 Move       中身: 行き先の本体の名前 \0 u32 LE 引き継ぎの長さ・引き継ぎ・最後に送るバッチ（空でもよい）。
//!                 入口は最後のバッチを送ってから、この人を行き先の本体へ Resume で渡す（切らない＝ロード画面なしの移動）。
//!                 行き先を知らなければ、元の本体へ Resume で返す
//!   16 Info       接続番号 0・中身: u64 LE アイテム・ブロックの一覧のハッシュ（同じ本体どうしだけ移れる）
//!
//! 本体を 2 つ以上持つとき: 入口は KARO_GATE_SERVERS="名前=ソケット,名前=ソケット" で本体ごとのソケットを待つ
//! （最初のものが、新しく入った人の行き先）。本体は今までどおり KARO_GATE=<自分のソケット> でつなぐ。

use crate::proto::nbt::{Compound, Value};
use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

/// 入口と本体をつなぐ口。パス（Unix ソケット・同じ機）か、`tcp:IP:ポート`（ほかの機の本体。12/16）
#[cfg(unix)]
pub enum Stream {
    Unix(UnixStream),
    Tcp(std::net::TcpStream),
}
#[cfg(unix)]
impl Stream {
    pub fn connect(spec: &str) -> io::Result<Self> {
        match spec.strip_prefix("tcp:") {
            Some(a) => {
                let s = std::net::TcpStream::connect(a)?;
                let _ = s.set_nodelay(true);
                Ok(Stream::Tcp(s))
            }
            None => Ok(Stream::Unix(UnixStream::connect(spec)?)),
        }
    }
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(match self {
            Stream::Unix(s) => Stream::Unix(s.try_clone()?),
            Stream::Tcp(s) => Stream::Tcp(s.try_clone()?),
        })
    }
}
#[cfg(unix)]
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => s.read(b),
            Stream::Tcp(s) => s.read(b),
        }
    }
}
#[cfg(unix)]
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => s.write(b),
            Stream::Tcp(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Unix(s) => s.flush(),
            Stream::Tcp(s) => s.flush(),
        }
    }
}

/// 入口が本体を待つ口（Unix ソケットか TCP）
#[cfg(unix)]
pub enum Listener {
    Unix(UnixListener),
    Tcp(std::net::TcpListener),
}
#[cfg(unix)]
impl Listener {
    /// `tcp:IP:ポート` か Unix ソケットのパスで待つ
    pub fn bind(spec: &str) -> io::Result<Self> {
        match spec.strip_prefix("tcp:") {
            Some(a) => Ok(Listener::Tcp(std::net::TcpListener::bind(a)?)),
            None => {
                let _ = std::fs::remove_file(spec);
                Ok(Listener::Unix(UnixListener::bind(spec)?))
            }
        }
    }
    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        match self {
            Listener::Unix(l) => l.set_nonblocking(on),
            Listener::Tcp(l) => l.set_nonblocking(on),
        }
    }
    pub fn accept(&self) -> io::Result<Stream> {
        match self {
            Listener::Unix(l) => l.accept().map(|(s, _)| Stream::Unix(s)),
            Listener::Tcp(l) => l.accept().map(|(s, _)| {
                let _ = s.set_nonblocking(false);
                let _ = s.set_nodelay(true);
                Stream::Tcp(s)
            }),
        }
    }
}

/// Windows 版は入口（karo-gate）を持たない。つなごうとするとエラーになる
#[cfg(not(unix))]
pub struct Stream;
#[cfg(not(unix))]
impl Stream {
    fn connect(_: &str) -> io::Result<Self> {
        Err(io::Error::other("Windows では入口（karo-gate）は使えない"))
    }
    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self)
    }
}
#[cfg(not(unix))]
impl Read for Stream {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}
#[cfg(not(unix))]
impl Write for Stream {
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
pub const CORES: u8 = 6;
pub const SEND: u8 = 10;
pub const DISCONNECT: u8 = 11;
pub const STASH: u8 = 12;
pub const STATUS: u8 = 13;
pub const DETACH: u8 = 14;
pub const MOVE: u8 = 15;
pub const INFO: u8 = 16;

/// 入口が持つ本体 1 つ（Cores の 1 行）
#[derive(Debug, Clone, PartialEq)]
pub struct CoreInfo {
    pub name: String,
    pub catalog: u64,
    pub up: bool,
    /// これを受け取った本体自身か
    pub me: bool,
}

pub fn cores_body(list: &[CoreInfo]) -> Vec<u8> {
    list.iter().map(|c| format!("{}\t{}\t{}\t{}\n", c.name, c.catalog, c.up as u8, c.me as u8)).collect::<String>().into_bytes()
}

pub fn parse_cores(b: &[u8]) -> Vec<CoreInfo> {
    String::from_utf8_lossy(b)
        .lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            Some(CoreInfo { name: it.next()?.to_string(), catalog: it.next()?.parse().ok()?, up: it.next()? == "1", me: it.next()? == "1" })
        })
        .collect()
}

/// Move の中身を作る
pub fn move_body(target: &str, stash: &[u8], last: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(target.len() + 5 + stash.len() + last.len());
    b.extend_from_slice(target.as_bytes());
    b.push(0);
    b.extend_from_slice(&(stash.len() as u32).to_le_bytes());
    b.extend_from_slice(stash);
    b.extend_from_slice(last);
    b
}

/// Move の中身を読む（行き先・引き継ぎ・最後のバッチ）
pub fn parse_move(b: &[u8]) -> Option<(&str, &[u8], &[u8])> {
    let z = b.iter().position(|&c| c == 0)?;
    let target = std::str::from_utf8(&b[..z]).ok()?;
    let n = u32::from_le_bytes(b.get(z + 1..z + 5)?.try_into().ok()?) as usize;
    let stash = b.get(z + 5..z + 5 + n)?;
    Some((target, stash, &b[z + 5 + n..]))
}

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
    w: io::BufWriter<Stream>,
    pub rx: mpsc::Receiver<(u8, u64, Vec<u8>)>,
}

impl GateClient {
    pub fn connect(path: &str) -> io::Result<Self> {
        let s = Stream::connect(path)?;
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
    /// 別の本体（別のワールド）から移ってきた。新しい本体は、ワールドごとに違う物（効果・ルール・次元…）も送り直す
    pub moved: bool,
    /// 移る前にいた次元（クライアントが今いると思っている次元）
    pub dim: i32,
    /// クライアントのキャッシュ（blob）が有効（ClientCacheStatus は入るときにしか来ないので引き継ぐ。12/21 に後ろへ足した）
    pub blob_cache: bool,
    /// 前の本体がこちらから閉じて、クライアントの「閉じた」をまだ受け取っていない画面の番号。次の本体が代わりに返事をする。
    /// None = 前の本体が、この項目の無い版だった（12/23 に後ろへ足した）
    pub closed: Option<Vec<u8>>,
    /// クライアントが保存した位置にいて、入れ替えの間も自分で動き続けている（乗り物・ベッド・移している途中でない）。
    /// 次の本体は位置を送り直さない（12/24 に後ろへ足した。None = 送り直す・前の版）
    pub going: Option<Going>,
}

/// 入れ替えの間の動きを、次の本体が続きから確かめるための値
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Going {
    /// 最後の 1 tick に動いた距離（ブロック）
    pub step: f32,
    /// まわりの何チャンクまで、もうクライアントに届けてあるか
    pub had: u8,
    /// 1 滑空・2 泳ぐ・4 這う・8 走る（クライアントは始めたときに 1 回言うだけ）
    pub pose: u8,
}

/// 入れ替わる本体が受け取ったまま扱っていない包み（動き・設置・チャットなど）。次の本体が、引き継いだ人ごとに、入口の取り置きより先に扱う
#[derive(Debug, Clone, PartialEq)]
pub struct Left {
    pub id: u64,
    /// 中の「閉じた」（ContainerClose）には、前の本体がもう返事をした
    pub closed_done: bool,
    pub data: Vec<u8>,
}

impl Left {
    /// 落ちている物などと同じ引き継ぎのファイルに入れる（Entities::handoff_save）
    pub fn to_nbt(&self) -> Value {
        let mut c = Compound::new();
        c.insert("Conn", Value::Long(self.id as i64));
        c.insert("ClosedDone", Value::Byte(self.closed_done as i8));
        c.insert("Data", Value::ByteArray(self.data.clone()));
        Value::Compound(c)
    }

    pub fn from_nbt(v: &Value) -> Option<Self> {
        let Value::Compound(c) = v else { return None };
        let Some(Value::ByteArray(d)) = c.get("Data") else { return None };
        Some(Self { id: c.int("Conn")? as u64, closed_done: c.int("ClosedDone")? != 0, data: d.clone() })
    }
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
        b.push(self.moved as u8);
        b.extend_from_slice(&self.dim.to_le_bytes());
        b.push(self.blob_cache as u8);
        if let Some(v) = &self.closed {
            let v = &v[..v.len().min(u8::MAX as usize)];
            b.push(v.len() as u8);
            b.extend_from_slice(v);
            let g = self.going.unwrap_or(Going { step: -1.0, had: 0, pose: 0 });
            b.extend_from_slice(&g.step.to_le_bytes());
            b.extend_from_slice(&[g.had, g.pose]);
        }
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
        let moved = take(&mut o, 1).is_some_and(|b| b[0] != 0);
        let dim = take(&mut o, 4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
        let blob_cache = take(&mut o, 1).is_some_and(|b| b[0] != 0);
        let closed = take(&mut o, 1).map(|b| b[0] as usize).and_then(|n| take(&mut o, n).map(|b| b.to_vec()));
        let going = take(&mut o, 6).map(|b| Going { step: f32::from_le_bytes(b[..4].try_into().unwrap()), had: b[4], pose: b[5] }).filter(|g| g.step >= 0.0);
        Some(Self { compression, threshold, runtime_id, uuid, chunk_radius, login, transport_key: (!key.is_empty()).then_some(key), catalog, proto, moved, dim, blob_cache, closed, going })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 入れ替わる本体が扱っていない包みは、引き継ぎのファイルを通しても届いた順・中身のまま
    #[test]
    fn left_round_trip() {
        use crate::proto::nbt::{Enc, read_compound, to_bytes};
        let l = vec![Left { id: 7, closed_done: true, data: vec![1, 0, 255] }, Left { id: 1 << 40, closed_done: false, data: vec![] }, Left { id: 7, closed_done: false, data: vec![4; 70000] }];
        let mut c = Compound::new();
        c.insert("Input", Value::List(10, l.iter().map(Left::to_nbt).collect()));
        let b = to_bytes(Enc::LittleEndian, &c);
        let r = read_compound(&mut crate::proto::io::Reader::new(&b), Enc::LittleEndian).unwrap();
        let Some(Value::List(_, v)) = r.get("Input") else { panic!() };
        assert_eq!(v.iter().filter_map(Left::from_nbt).collect::<Vec<_>>(), l);
    }

    #[test]
    fn stash_round_trip() {
        let s = Stash { compression: true, threshold: 256, runtime_id: 42, uuid: [7; 16], chunk_radius: 12, login: vec![1, 2, 3], transport_key: Some("k".into()), catalog: 5, proto: 2259, moved: true, dim: 1, blob_cache: true, closed: Some(vec![7, 0]), going: Some(Going { step: 0.25, had: 9, pose: 1 }) };
        let d = Stash::decode(&s.encode()).unwrap();
        assert_eq!((d.runtime_id, d.chunk_radius, d.login, d.transport_key, d.proto), (42, 12, vec![1, 2, 3], Some("k".into()), 2259));
        assert_eq!((d.moved, d.dim, d.blob_cache), (true, 1, true));
        assert_eq!((d.closed, d.going), (Some(vec![7, 0]), s.going));
        assert_eq!(Stash::decode(&Stash { going: None, ..s.clone() }.encode()).unwrap().going, None);
        // 閉じた画面が無い・項目が無い、を区別する
        for c in [None, Some(vec![])] {
            assert_eq!(Stash::decode(&Stash { closed: c.clone(), ..s.clone() }.encode()).unwrap().closed, c);
        }
        // 古い形（後ろの 6 バイト = going が無い。その前の 3 バイト = closed も無い。さらに 6 バイト無い）も読める
        let e = s.encode();
        let old = Stash::decode(&e[..e.len() - 6]).unwrap();
        assert_eq!((old.closed, old.going), (Some(vec![7, 0]), None));
        let old = Stash::decode(&e[..e.len() - 9]).unwrap();
        assert_eq!((old.moved, old.dim, old.blob_cache, old.closed), (true, 1, true, None));
        let old = Stash::decode(&e[..e.len() - 15]).unwrap();
        assert_eq!((old.moved, old.dim, old.proto, old.blob_cache, old.closed), (false, 0, 2259, false, None));
    }

    #[test]
    fn move_and_cores() {
        let b = move_body("earth", &[1, 2, 3], &[9, 9]);
        assert_eq!(parse_move(&b), Some(("earth", &[1u8, 2, 3][..], &[9u8, 9][..])));
        assert_eq!(parse_move(&move_body("a", &[], &[])), Some(("a", &[][..], &[][..])));
        assert_eq!(parse_move(b"abc"), None);
        let l = vec![CoreInfo { name: "lobby".into(), catalog: 7, up: true, me: true }, CoreInfo { name: "earth".into(), catalog: u64::MAX, up: false, me: false }];
        assert_eq!(parse_cores(&cores_body(&l)), l);
    }

    #[test]
    fn frame_round_trip() {
        let mut b = vec![];
        write_frame(&mut b, PACKET, 9, b"abc").unwrap();
        let (k, c, body) = read_frame(&mut &b[..]).unwrap();
        assert_eq!((k, c, body.as_slice()), (PACKET, 9, &b"abc"[..]));
    }
}
