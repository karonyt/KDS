//! Java の人の転送（統合版の Transfer）で、行き先に Java の口があるかを先に確かめる（fx.rs の transfer から）。
//!
//! KARO_JAVA_TRANSFER_PORT（行き先の名前はそのまま・口だけ替える）は、行き先が karo（Java の口あり）のときしか正しくない。
//! Earth のゲート（ダンジョン鯖）・ロビー・派遣の行き先が BDS のままだと、Java の人は繋がらずに切られ、Earth へ戻ると
//! スクリプトが「違う鯖にいる」とまた転送する（行ったり来たり）。そこで、口の決まりが KARO_JAVA_TRANSFER_PORT だけのときは、
//! 別の thread で行き先の Java の口へ Server List Ping（handshake → status）を打ち、返事が来たときだけ TRANSFER を送る。
//! 返事が無ければ移さずに知らせる（スクリプトは移動の確認が取れないので、持ち物の固定を外して「移動できなかった」に戻す）。
//! KARO_JAVA_TRANSFER に書いた行き先は運営が決めたものなので確かめない。

use super::codec::W;
use super::net::WCmd;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::Sender;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_millis(1500);

fn varint(v: &mut Vec<u8>, mut x: u32) {
    loop {
        if x & !0x7f == 0 {
            v.push(x as u8);
            return;
        }
        v.push((x as u8 & 0x7f) | 0x80);
        x >>= 7;
    }
}

/// 行き先の Java の口が Server List Ping に答えるか（答えの JSON に "version" がある）
pub(crate) fn java_answers(host: &str, port: u16, protocol: i32) -> bool {
    let Some(addr) = (host, port).to_socket_addrs().ok().and_then(|mut a| a.next()) else { return false };
    let Ok(mut s) = TcpStream::connect_timeout(&addr, TIMEOUT) else { return false };
    let _ = s.set_read_timeout(Some(TIMEOUT));
    let _ = s.set_write_timeout(Some(TIMEOUT));
    let mut body = vec![0u8];
    varint(&mut body, protocol as u32);
    varint(&mut body, host.len() as u32);
    body.extend_from_slice(host.as_bytes());
    body.extend_from_slice(&port.to_be_bytes());
    body.push(1);
    let mut pk = vec![];
    varint(&mut pk, body.len() as u32);
    pk.extend_from_slice(&body);
    pk.extend_from_slice(&[1, 0]);
    if s.write_all(&pk).is_err() {
        return false;
    }
    let mut buf = vec![0u8; 2048];
    let mut got = 0;
    while got < buf.len() {
        match s.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                got += n;
                if buf[..got].windows(9).any(|w| w == b"\"version\"") {
                    return true;
                }
            }
        }
    }
    false
}

fn chat(data: &super::data::JavaData, text: &str) -> W {
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SYSTEM_CHAT"));
    w.text(text).bool(false);
    w
}

/// 確かめてから移す（別の thread。tick を止めない）
pub(crate) fn go(tx: Sender<WCmd>, name: String, host: String, port: u16, bed: (String, u16)) {
    let data = super::data::get();
    std::thread::spawn(move || {
        if java_answers(&host, port, data.protocol) {
            eprintln!("java: {name} を {host}:{port} へ移す（統合版の行き先 {}:{}・Java の口の返事あり）", bed.0, bed.1);
            let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_TRANSFER"));
            w.string(&host).varint(port as i32);
            let _ = tx.send(WCmd::Pkt(w.finish()));
        } else {
            eprintln!("java: {name} の移動先 {}:{} の Java の口 {host}:{port} が答えない（移さない）", bed.0, bed.1);
            let _ = tx.send(WCmd::Pkt(chat(data, &format!("§cこの行き先（{}:{}）は Java 版ではまだ移れません", bed.0, bed.1)).finish()));
        }
    });
}
