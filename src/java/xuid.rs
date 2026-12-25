//! Java 版の人の XUID（数字だけ）。
//!
//! - 範囲: 8000000000000000000 〜 8999999999999999999（19 桁・i64 に収まる）。本物の Xbox の XUID は 2535… の 16 桁前後
//!   （0x0009… の 64bit）なので重ならない。
//! - 決め方: SHA-256("karo-java-xuid\0" + UUID の 16 バイト) の先頭 8 バイト（BE の u64）を 10^18 で割った余り + 8×10^18。
//!   同じ Java アカウント（UUID）はどの KDS でも同じ番号になる。
//! - 表: <ワールド>/java-xuids.tsv（UUID の 16 進 32 文字 TAB 番号）。万一ほかの UUID と同じ番号になったら +1 して空きを探し、表に残す
//!   （以後は表の番号を使う）。ロビーから中継された人は、ロビーが決めた番号（中継の情報に入っている）をそのまま使って表に残す。
//! - 前の ID "java-<uuid 16 進>"（12/20 まで）: players/ の .dat・スクリプトの記録（player.id の対応）・権限を、初めて入ったときに移す（play.rs）。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const BASE: i64 = 8_000_000_000_000_000_000;
pub const SPAN: u64 = 1_000_000_000_000_000_000;

/// 決まった計算の番号（表を見ない）
pub fn compute(uuid: &[u8; 16]) -> i64 {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(b"karo-java-xuid\0");
    h.update(uuid);
    let d = h.finalize();
    let v = u64::from_be_bytes(d[..8].try_into().unwrap());
    BASE + (v % SPAN) as i64
}

/// Java 版の人の XUID か（数字の範囲、または前の "java-…"）
pub fn is_java(x: &str) -> bool {
    if x.starts_with("java-") {
        return true;
    }
    x.len() == 19 && x.bytes().all(|b| b.is_ascii_digit()) && x.parse::<i64>().is_ok_and(|v| (BASE..BASE + SPAN as i64).contains(&v))
}

/// 前の ID（12/20 まで）
pub fn legacy(uuid: &[u8; 16]) -> String {
    super::java_id(uuid)
}

struct Table {
    path: PathBuf,
    by_uuid: HashMap<[u8; 16], i64>,
    by_num: HashMap<i64, [u8; 16]>,
}

impl Table {
    fn load(path: PathBuf) -> Table {
        let mut t = Table { path, by_uuid: HashMap::new(), by_num: HashMap::new() };
        if let Ok(s) = std::fs::read_to_string(&t.path) {
            for l in s.lines() {
                let mut f = l.split('\t');
                let (Some(u), Some(n)) = (f.next(), f.next()) else { continue };
                let (Some(u), Ok(n)) = (super::codec::parse_uuid(u.trim()), n.trim().parse::<i64>()) else { continue };
                t.put(u, n);
            }
        }
        t
    }
    /// 後の行が勝つ
    fn put(&mut self, u: [u8; 16], n: i64) {
        if let Some(old) = self.by_uuid.insert(u, n) {
            if self.by_num.get(&old) == Some(&u) {
                self.by_num.remove(&old);
            }
        }
        self.by_num.insert(n, u);
    }
    fn append(&self, u: &[u8; 16], n: i64) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match std::fs::OpenOptions::new().create(true).append(true).open(&self.path) {
            Ok(mut f) => {
                let _ = writeln!(f, "{}\t{n}", super::codec::uuid_hex(u));
            }
            Err(e) => eprintln!("java: XUID の表 {} に書けない: {e}", self.path.display()),
        }
    }
    fn get_or_assign(&mut self, u: &[u8; 16]) -> i64 {
        if let Some(n) = self.by_uuid.get(u) {
            return *n;
        }
        let mut n = compute(u);
        // 別の UUID が使っていたら次の空き（範囲の中で回る）
        while self.by_num.get(&n).is_some_and(|o| o != u) {
            eprintln!("java: XUID {n} はほかの Java アカウントが使っている（次の番号にする）");
            n = if n + 1 >= BASE + SPAN as i64 { BASE } else { n + 1 };
        }
        self.put(*u, n);
        self.append(u, n);
        n
    }
    fn record(&mut self, u: &[u8; 16], n: i64) {
        if self.by_uuid.get(u) == Some(&n) {
            return;
        }
        if let Some(o) = self.by_num.get(&n).filter(|o| *o != u) {
            eprintln!("java: 中継元が決めた XUID {n} は、この鯖の表ではほかの Java アカウント {} のもの（中継元に合わせる）", super::codec::uuid_hex(o));
        }
        self.put(*u, n);
        self.append(u, n);
    }
}

static TABLE: Mutex<Option<Table>> = Mutex::new(None);

fn with<R>(dir: &Path, f: impl FnOnce(&mut Table) -> R) -> R {
    let mut g = TABLE.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.join("java-xuids.tsv");
    if g.as_ref().is_none_or(|t| t.path != path) {
        *g = Some(Table::load(path));
    }
    f(g.as_mut().unwrap())
}

/// 表の置き場所（ワールドのフォルダ。players/ の隣）
pub fn dir_of(shared: &crate::game::session::Shared) -> PathBuf {
    shared.players_dir.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
}

/// この鯖で決める（ロビー・直接入った人）
pub fn get_or_assign(dir: &Path, uuid: &[u8; 16]) -> String {
    with(dir, |t| t.get_or_assign(uuid)).to_string()
}

/// 中継元（ロビー）が決めた番号を使う。おかしな値なら None（呼ぶ側はこの鯖で決める）
pub fn record_forwarded(dir: &Path, uuid: &[u8; 16], xuid: &str) -> Option<String> {
    let n: i64 = xuid.parse().ok().filter(|v| (BASE..BASE + SPAN as i64).contains(v))?;
    with(dir, |t| t.record(uuid, n));
    Some(n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_and_stable() {
        let u = [7u8; 16];
        let a = compute(&u);
        assert_eq!(a, compute(&u));
        assert!((BASE..BASE + SPAN as i64).contains(&a));
        assert_eq!(a.to_string().len(), 19);
        assert!(is_java(&a.to_string()));
        assert!(!is_java("2535412345678901"));
        assert!(!is_java("9000000000000000000"));
        assert!(is_java("java-00"));
        assert_ne!(compute(&[1u8; 16]), compute(&[2u8; 16]));
    }

    #[test]
    fn table_collision_and_reload() {
        let dir = std::env::temp_dir().join(format!("karo-xuid-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (u1, u2) = ([1u8; 16], [2u8; 16]);
        // u2 の計算の番号を u1 が先に使っている（衝突を作る）
        let n2 = compute(&u2);
        std::fs::write(dir.join("java-xuids.tsv"), format!("{}\t{n2}\n", crate::java::codec::uuid_hex(&u1))).unwrap();
        *TABLE.lock().unwrap() = None;
        let a1 = get_or_assign(&dir, &u1);
        let a2 = get_or_assign(&dir, &u2);
        assert_eq!(a1, n2.to_string());
        assert_eq!(a2, (n2 + 1).to_string());
        // 読み直しても同じ
        *TABLE.lock().unwrap() = None;
        assert_eq!(get_or_assign(&dir, &u2), a2);
        assert_eq!(get_or_assign(&dir, &u1), a1);
        // 中継元の番号
        let u3 = [3u8; 16];
        assert_eq!(record_forwarded(&dir, &u3, "8000000000000000005").as_deref(), Some("8000000000000000005"));
        assert_eq!(get_or_assign(&dir, &u3), "8000000000000000005");
        assert_eq!(record_forwarded(&dir, &u3, "2535400000000001"), None);
        *TABLE.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
