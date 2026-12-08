//! 接続前（オフライン）のメッセージ: サーバー一覧の ping と、接続を開く 2 往復。

use std::net::{IpAddr, SocketAddr};

pub const RAKNET_PROTOCOL: u8 = 11;
pub const MAGIC: [u8; 16] = [
    0x00, 0xff, 0xff, 0x00, 0xfe, 0xfe, 0xfe, 0xfe, 0xfd, 0xfd, 0xfd, 0xfd, 0x12, 0x34, 0x56, 0x78,
];

pub const ID_UNCONNECTED_PING: u8 = 0x01;
pub const ID_UNCONNECTED_PING_OPEN: u8 = 0x02;
pub const ID_OPEN_CONNECTION_REQUEST_1: u8 = 0x05;
pub const ID_OPEN_CONNECTION_REPLY_1: u8 = 0x06;
pub const ID_OPEN_CONNECTION_REQUEST_2: u8 = 0x07;
pub const ID_OPEN_CONNECTION_REPLY_2: u8 = 0x08;
pub const ID_INCOMPATIBLE_PROTOCOL: u8 = 0x19;
pub const ID_UNCONNECTED_PONG: u8 = 0x1c;

/// UDP の 1 パケットを読んで、返すべき応答を作る。
pub enum Offline {
    Reply(Vec<u8>),
    /// 接続が開いた（OCR2 を受けた）。MTU と client GUID。
    Opened { reply: Vec<u8>, mtu: u16, client_guid: i64 },
    Ignore,
}

pub struct OfflineHandler {
    pub server_guid: i64,
    pub max_mtu: u16,
}

/// 1 つの IP へ返す数の上限（1 秒に 20・ため 40）。ping は 33 バイトで pong は 100 バイトを超えるので、
/// 送り元を偽った ping で他人へ大量に返させる（反射攻撃）のに使わせない。一覧の ping は 1 人 1 秒に 1〜2 回。
const REPLY_PER_SEC: f32 = 20.0;
const REPLY_BURST: f32 = 40.0;

static REPLIES: std::sync::Mutex<Option<std::collections::HashMap<IpAddr, (f32, std::time::Instant)>>> = std::sync::Mutex::new(None);

fn allow_reply(ip: IpAddr) -> bool {
    if ip.is_loopback() {
        return true;
    }
    let now = std::time::Instant::now();
    let mut g = REPLIES.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(Default::default);
    if m.len() > 8192 {
        m.retain(|_, (t, at)| *t + now.duration_since(*at).as_secs_f32() * REPLY_PER_SEC < REPLY_BURST);
    }
    let e = m.entry(ip).or_insert((REPLY_BURST, now));
    e.0 = (e.0 + now.duration_since(e.1).as_secs_f32() * REPLY_PER_SEC).min(REPLY_BURST);
    e.1 = now;
    if e.0 < 1.0 {
        return false;
    }
    e.0 -= 1.0;
    true
}

impl OfflineHandler {
    pub fn handle(&self, b: &[u8], from: SocketAddr, pong_data: &str) -> Offline {
        if b.is_empty() || !matches!(b[0], ID_UNCONNECTED_PING | ID_UNCONNECTED_PING_OPEN | ID_OPEN_CONNECTION_REQUEST_1 | ID_OPEN_CONNECTION_REQUEST_2) {
            return Offline::Ignore;
        }
        if !allow_reply(from.ip()) {
            return Offline::Ignore;
        }
        match b[0] {
            ID_UNCONNECTED_PING | ID_UNCONNECTED_PING_OPEN => {
                if b.len() < 33 || b[9..25] != MAGIC {
                    return Offline::Ignore;
                }
                let ping_time = &b[1..9];
                let data = pong_data.as_bytes();
                let mut out = Vec::with_capacity(35 + data.len());
                out.push(ID_UNCONNECTED_PONG);
                out.extend_from_slice(ping_time);
                out.extend_from_slice(&self.server_guid.to_be_bytes());
                out.extend_from_slice(&MAGIC);
                out.extend_from_slice(&(data.len() as u16).to_be_bytes());
                out.extend_from_slice(data);
                Offline::Reply(out)
            }
            ID_OPEN_CONNECTION_REQUEST_1 => {
                if b.len() < 18 || b[1..17] != MAGIC {
                    return Offline::Ignore;
                }
                if b[17] != RAKNET_PROTOCOL {
                    let mut out = vec![ID_INCOMPATIBLE_PROTOCOL, RAKNET_PROTOCOL];
                    out.extend_from_slice(&MAGIC);
                    out.extend_from_slice(&self.server_guid.to_be_bytes());
                    return Offline::Reply(out);
                }
                // MTU はパディング込みの長さ + IP(20) + UDP(8)。
                let mtu = ((b.len() + 28) as u16).min(self.max_mtu);
                let mut out = vec![ID_OPEN_CONNECTION_REPLY_1];
                out.extend_from_slice(&MAGIC);
                out.extend_from_slice(&self.server_guid.to_be_bytes());
                out.push(0); // security(cookie) なし
                out.extend_from_slice(&mtu.to_be_bytes());
                Offline::Reply(out)
            }
            ID_OPEN_CONNECTION_REQUEST_2 => {
                if b.len() < 17 || b[1..17] != MAGIC {
                    return Offline::Ignore;
                }
                let rest = &b[17..];
                let asz = addr_size(rest);
                if rest.len() < asz + 10 {
                    return Offline::Ignore;
                }
                let mtu = u16::from_be_bytes([rest[asz], rest[asz + 1]]).min(self.max_mtu);
                let client_guid = i64::from_be_bytes(rest[asz + 2..asz + 10].try_into().unwrap());
                let mut out = vec![ID_OPEN_CONNECTION_REPLY_2];
                out.extend_from_slice(&MAGIC);
                out.extend_from_slice(&self.server_guid.to_be_bytes());
                put_addr(&mut out, from);
                out.extend_from_slice(&mtu.to_be_bytes());
                out.push(0); // encryption なし
                Offline::Opened { reply: out, mtu, client_guid }
            }
            _ => Offline::Ignore,
        }
    }
}

pub fn addr_size(b: &[u8]) -> usize {
    if b.is_empty() || b[0] == 4 || b[0] == 0 { 7 } else { 29 }
}

pub fn put_addr(out: &mut Vec<u8>, a: SocketAddr) {
    match a.ip() {
        IpAddr::V4(ip) => {
            out.push(4);
            for o in ip.octets() {
                out.push(!o);
            }
            out.extend_from_slice(&a.port().to_be_bytes());
        }
        IpAddr::V6(ip) => {
            out.push(6);
            out.extend_from_slice(&23u16.to_le_bytes());
            out.extend_from_slice(&a.port().to_be_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&ip.octets());
            out.extend_from_slice(&[0; 4]);
        }
    }
}

pub fn read_addr(b: &[u8]) -> Option<(SocketAddr, usize)> {
    match *b.first()? {
        4 | 0 => {
            if b.len() < 7 {
                return None;
            }
            let ip = std::net::Ipv4Addr::new(!b[1], !b[2], !b[3], !b[4]);
            let port = u16::from_be_bytes([b[5], b[6]]);
            Some((SocketAddr::new(ip.into(), port), 7))
        }
        _ => {
            if b.len() < 29 {
                return None;
            }
            let port = u16::from_be_bytes([b[3], b[4]]);
            let ip: [u8; 16] = b[9..25].try_into().ok()?;
            Some((SocketAddr::new(std::net::Ipv6Addr::from(ip).into(), port), 29))
        }
    }
}
