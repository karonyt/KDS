//! 統合版 26.70（protocol 2259 ほか）の人を、1.26.66 の KDS のまま入れる。
//!
//! 26.70 で形が変わったパケットは少ない（Mojang の bedrock-protocol-docs v1.26.70-preview.26 と、
//! gophertunnel の「Support for 1.26.70」#563 で確かめた。12/9）。送るものは、まとめを圧縮する直前（BatchCodec::encode_body）に
//! 26.70 の形へ書き換える。全員に同じ中身を配る仕組み（players.rs の配る箱）はそのまま使える。
//!
//! 送る（クライアントへ）:
//! - NetworkSettings: 最後に SCTP の立て直しの型（u8、0 = 既定）が付いた
//! - Text: 翻訳・ポップアップ・ジュークボックスの型だけ、引数の並びのあとに Queue（bool）が入った
//! - PlaySound: 最後に「遅らせる秒」（optional f32）と「付ける相手」（optional）が付いた
//! - Transfer: 最後に UI の選び（optional）が付いた
//! - StartGame: ServerJoinInformation に ManagedChat（optional）が足された。KDS は ServerJoinInformation を送らないので変わらない
//! - ResourcePackStack: IncludeEditorPacks（bool）→ EditorPackTypes（u8）。大きさは同じ（0 = なし）
//!
//! 受け取る（クライアントから）: CommandBlockUpdate・StructureBlockUpdate の最後に bool が 1 つ増えた（読み残しは捨てるので
//! そのまま読める）。PlayerAuthInput の印 InternalUpdate は SwapOffhand に変わった（同じ位置）。
//! ItemStackRequest の CraftReserved は CraftDiscPress になった（同じ形）。
//!
//! ブロックの番号は状態のハッシュ（use_block_network_id_hashes）なので、状態の持ち方が同じなら版で変わらない。
//! 表（data/vanilla）は 12/9 に BDS 1.26.70.3 から作り直し、26.70 の新しいブロック・アイテムも入っている。
//! 26.70 で状態が増えた既存のブロック（リピーターの locked・足場の bottom）は 26.70 の番号で送る
//! （tools/build-all/patch-states-2670.py・crate::data::added_state。12/10）。この 3 つは、1.26.66 のままの人には知らないブロックに見える。

use std::sync::OnceLock;

/// KDS の表（data/vanilla）の版の protocol
pub fn base() -> i32 {
    crate::data::vanilla().protocol
}

/// 26.70 の形で話す protocol（2259 = 26.70 preview.26・gophertunnel #563）。
/// 正式版で番号が変わったときは、本体を作り直さずに KARO_EXTRA_PROTOCOLS（server.properties なら extra-protocols）に足す
pub fn new_protocols() -> &'static [i32] {
    static V: OnceLock<Vec<i32>> = OnceLock::new();
    V.get_or_init(|| {
        let mut v = vec![2259];
        if let Ok(s) = std::env::var("KARO_EXTRA_PROTOCOLS") {
            v.extend(s.split(',').filter_map(|x| x.trim().parse::<i32>().ok()));
        }
        v.sort();
        v.dedup();
        v
    })
}

/// その protocol の人を入れられるか
pub fn accepts(proto: i32) -> bool {
    proto == base() || new_protocols().contains(&proto)
}

/// 26.70 の形で話すか
pub fn is_new(proto: i32) -> bool {
    proto != base() && new_protocols().contains(&proto)
}

/// サーバー一覧（RakNet の pong・GET /v1/join）に出す protocol・版。
/// KARO_ADVERTISE_PROTOCOL があればそれ。無ければ、入れられるいちばん新しい protocol（今は 2259 = 1.26.70）。
/// 12/13: 前は無いと表の版（2225 = 1.26.60 の番号）を出していて、ロビー（KARO_ADVERTISE_PROTOCOL=2259）以外の KDS は
/// 「古いサーバー」に見えていた。PC はそのまま入るが、ゲーム機はロビーからの移動（Transfer）で入れなかった
pub fn advertised() -> (i32, &'static str) {
    static V: OnceLock<(i32, String)> = OnceLock::new();
    let (p, v) = V.get_or_init(|| {
        let env = std::env::var("KARO_ADVERTISE_PROTOCOL").ok().and_then(|s| s.trim().parse::<i32>().ok());
        let p = env.unwrap_or_else(newest);
        if p == base() {
            (p, crate::data::vanilla().game_version.clone())
        } else {
            (p, std::env::var("KARO_ADVERTISE_VERSION").unwrap_or_else(|_| "1.26.70".into()))
        }
    });
    (*p, v.as_str())
}

/// 入れられるいちばん新しい protocol
pub fn newest() -> i32 {
    new_protocols().iter().copied().max().unwrap_or_else(base).max(base())
}

const TEXT: u32 = 9;
const COMMAND_OUTPUT: u32 = 79;
const TRANSFER: u32 = 85;
const PLAY_SOUND: u32 = 86;
const NETWORK_SETTINGS: u32 = 143;

fn varuint(b: &[u8], i: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    let mut shift = 0;
    loop {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u32) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 28 {
            return None;
        }
    }
}

fn skip_string(b: &[u8], i: &mut usize) -> Option<()> {
    let n = varuint(b, i)? as usize;
    if *i + n > b.len() {
        return None;
    }
    *i += n;
    Some(())
}

/// 1 つのパケット（見出しの varint から）→ 26.70 の形。変えないものは None
fn upgrade(p: &[u8]) -> Option<Vec<u8>> {
    let mut i = 0;
    let head = varuint(p, &mut i)?;
    match head & 0x3ff {
        NETWORK_SETTINGS => {
            let mut o = p.to_vec();
            o.push(0); // SCTP の立て直し: 既定
            Some(o)
        }
        PLAY_SOUND => {
            let mut o = p.to_vec();
            o.extend_from_slice(&[0, 0]); // 遅らせる秒・付ける相手: なし
            Some(o)
        }
        TRANSFER => {
            let mut o = p.to_vec();
            o.push(0); // UI の選び: なし
            Some(o)
        }
        COMMAND_OUTPUT => {
            // 送り主（文字・UUID 16・文字・i64）・型の文字・u32・文の数。文ごとに（文字・bool・引数の文字…）のあとへ RawMessage「なし」を足す
            // （無いとクライアントは返事を読めない: gt-join-2670 が decode CommandOutput: EOF。12/9）
            let mut j = i;
            skip_string(p, &mut j)?;
            j += 16;
            skip_string(p, &mut j)?;
            j += 8;
            skip_string(p, &mut j)?;
            j += 4;
            let n = varuint(p, &mut j)?;
            let mut o = Vec::with_capacity(p.len() + n as usize);
            o.extend_from_slice(p.get(..j)?);
            for _ in 0..n.min(4096) {
                let st = j;
                skip_string(p, &mut j)?;
                j += 1;
                let k = varuint(p, &mut j)?;
                for _ in 0..k.min(256) {
                    skip_string(p, &mut j)?;
                }
                o.extend_from_slice(p.get(st..j)?);
                o.push(0);
            }
            o.extend_from_slice(p.get(j..)?);
            Some(o)
        }
        TEXT => {
            // bool 翻訳・u8 分類・u8 型
            let ty = *p.get(i + 2)?;
            if !matches!(ty, 2..=4) {
                return None;
            }
            let mut j = i + 3;
            skip_string(p, &mut j)?;
            let n = varuint(p, &mut j)?;
            for _ in 0..n.min(64) {
                skip_string(p, &mut j)?;
            }
            let mut o = Vec::with_capacity(p.len() + 1);
            o.extend_from_slice(&p[..j]);
            o.push(0); // Queue: すぐ出す
            o.extend_from_slice(&p[j..]);
            Some(o)
        }
        _ => None,
    }
}

/// 長さ付きで並べたパケット（batch::append の形）を 26.70 の形へ。変えるものが無ければ写さない
pub fn upgrade_body(body: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    // まず変えるものがあるか（ほとんどのまとめは無い）
    let mut i = 0;
    let mut any = false;
    while i < body.len() {
        let Some(n) = varuint(body, &mut i) else { return body.into() };
        let n = n as usize;
        if i + n > body.len() {
            return body.into();
        }
        let mut k = i;
        if let Some(h) = varuint(body, &mut k) {
            if matches!(h & 0x3ff, TEXT | COMMAND_OUTPUT | TRANSFER | PLAY_SOUND | NETWORK_SETTINGS) {
                any = true;
                break;
            }
        }
        i += n;
    }
    if !any {
        return body.into();
    }
    let mut out = Vec::with_capacity(body.len() + 64);
    let mut i = 0;
    while i < body.len() {
        let Some(n) = varuint(body, &mut i) else { break };
        let n = n as usize;
        let Some(p) = body.get(i..i + n) else { break };
        match upgrade(p) {
            Some(q) => super::batch::append(&mut out, &q),
            None => super::batch::append(&mut out, p),
        }
        i += n;
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_translation_gets_queue() {
        let p = crate::proto::packets::text_translate("a.b", &["x", "y"]);
        let q = upgrade(&p).unwrap();
        assert_eq!(q.len(), p.len() + 1);
        // 終わり（xuid・platform id・filtered の 3 つ）の前に 0 が入る
        assert_eq!(&q[q.len() - 3..], &p[p.len() - 3..]);
        let raw = crate::proto::packets::text_raw("hi");
        assert!(upgrade(&raw).is_none());
    }

    #[test]
    fn command_output_gets_raw_message_flag() {
        let o = crate::proto::packets_cmd::CommandOrigin { origin: "player".into(), uuid_raw: [7; 16], request_id: "r".into(), player_unique_id: 5 };
        let msgs = vec![("a.b".to_string(), true, vec!["x".to_string(), "y".to_string()]), ("c".to_string(), false, vec![])];
        let p = crate::proto::packets_cmd::command_output(&o, 1, &msgs);
        let q = upgrade(&p).unwrap();
        assert_eq!(q.len(), p.len() + 2);
        // まとめの中に CommandOutput だけでも変わる
        let mut b = vec![];
        crate::proto::batch::append(&mut b, &p);
        assert_eq!(upgrade_body(&b).len(), b.len() + 2);
        let none = crate::proto::packets_cmd::command_output(&o, 0, &[]);
        assert_eq!(upgrade(&none).unwrap().len(), none.len());
    }

    #[test]
    fn body_untouched_without_changes() {
        let mut b = vec![];
        crate::proto::batch::append(&mut b, &crate::proto::packets::play_status(3));
        assert!(matches!(upgrade_body(&b), std::borrow::Cow::Borrowed(_)));
        crate::proto::batch::append(&mut b, &crate::proto::packets::transfer("a", 1));
        let u = upgrade_body(&b);
        assert_eq!(u.len(), b.len() + 1);
    }
}
