//! BDS と同じ設定ファイル: server.properties・permissions.json・allowlist.json。
//! 置き場所は KARO_ROOT（既定はカレントフォルダ）。無ければ BDS と同じ既定値で作る。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// BDS の server.properties の既定値（karo-server が読むもの）。
const DEFAULT_PROPERTIES: &str = "\
server-name=KaroServer
server-port=19132
# survival / creative / adventure
gamemode=survival
force-gamemode=false
# peaceful / easy / normal / hard
difficulty=easy
allow-cheats=false
max-players=10
online-mode=true
allow-list=false
view-distance=32
tick-distance=4
player-idle-timeout=30
level-name=Bedrock level
level-seed=
# visitor / member / operator
default-player-permission-level=member
texturepack-required=false
disable-player-interaction=false
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    Visitor = 0,
    Member = 1,
    Operator = 2,
}

impl Permission {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "visitor" => Some(Self::Visitor),
            "member" => Some(Self::Member),
            "operator" | "op" => Some(Self::Operator),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Visitor => "visitor",
            Self::Member => "member",
            Self::Operator => "operator",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Visitor => "ビジター",
            Self::Member => "メンバー",
            Self::Operator => "オペレーター",
        }
    }
}

pub struct Config {
    pub root: PathBuf,
    pub props: HashMap<String, String>,
    pub server_name: String,
    /// 0 サバイバル・1 クリエイティブ・2 アドベンチャー
    pub gamemode: i32,
    pub force_gamemode: bool,
    /// 0 ピースフル〜3 ハード
    pub difficulty: i32,
    pub allow_cheats: bool,
    pub max_players: usize,
    pub online_mode: bool,
    pub allow_list: bool,
    pub view_distance: i32,
    pub default_permission: Permission,
    pub disable_player_interaction: bool,
    pub level_seed: i64,
    /// xuid → 権限（permissions.json）
    pub permissions: RwLock<HashMap<String, Permission>>,
    /// 名前（小文字）と xuid（allowlist.json）
    pub allowlist: RwLock<Vec<AllowEntry>>,
}

#[derive(Clone, Debug)]
pub struct AllowEntry {
    pub name: String,
    pub xuid: String,
    pub ignores_player_limit: bool,
}

pub fn parse_properties(text: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            m.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    m
}

pub fn gamemode_from(s: &str) -> Option<i32> {
    match s.trim().to_ascii_lowercase().as_str() {
        "survival" | "s" | "0" => Some(0),
        "creative" | "c" | "1" => Some(1),
        "adventure" | "a" | "2" => Some(2),
        "spectator" | "sp" | "6" => Some(6),
        _ => None,
    }
}

pub fn difficulty_from(s: &str) -> Option<i32> {
    match s.trim().to_ascii_lowercase().as_str() {
        "peaceful" | "p" | "0" => Some(0),
        "easy" | "e" | "1" => Some(1),
        "normal" | "n" | "2" => Some(2),
        "hard" | "h" | "3" => Some(3),
        _ => None,
    }
}

/// BDS と同じく、seed が数でなければ文字列のハッシュ（Java の String.hashCode）。
fn seed_from(s: &str) -> i64 {
    if s.is_empty() {
        return 0;
    }
    s.parse::<i64>().unwrap_or_else(|_| s.chars().fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(c as i32)) as i64)
}

impl Config {
    /// 待ち受け（BDS と同じ server.properties から。12/8 ロビーの切り替えで、読まずに既定の 39140 で起きかけた）:
    /// - server-port: TCP（NetherNet の /v1/join）と、UDP の既定の番号
    /// - server-udp-ports=<公開 IP>:<外の番号の範囲>:<中の番号の範囲>（例 203.0.113.1:30000-30149:30000-30149）:
    ///   中の範囲の最初の番号で UDP を受け、公開 IP で知らせる。karo は外と中を同じ番号として知らせるので、違えば注意を出す
    /// 返すのは (TCP の番号, UDP の番号, 公開 IP)。無いものは None
    pub fn listen_from_props(&self) -> (Option<u16>, Option<u16>, Option<std::net::IpAddr>) {
        let port = self.props.get("server-port").and_then(|v| v.trim().parse().ok());
        let mut udp = None;
        let mut ip = None;
        if let Some(v) = self.props.get("server-udp-ports").map(|v| v.trim()).filter(|v| !v.is_empty()) {
            let f: Vec<&str> = v.split(':').collect();
            let first = |r: &str| r.split('-').next().and_then(|x| x.trim().parse::<u16>().ok());
            if f.len() == 3 {
                ip = f[0].trim().parse().ok();
                udp = first(f[2]);
                if first(f[1]) != udp {
                    eprintln!("karo-server: server-udp-ports の外と中の番号が違う（{v}）。karo は中の番号 {udp:?} を外にも知らせる");
                }
            } else {
                eprintln!("karo-server: server-udp-ports の形が分からない（{v}）。使わない");
            }
            if ip.is_none() && f.len() == 3 {
                eprintln!("karo-server: server-udp-ports の公開 IP が読めない（{v}）");
            }
        }
        (port, udp, ip)
    }

    pub fn load(root: &Path) -> std::io::Result<Self> {
        let pp = root.join("server.properties");
        if !pp.exists() {
            std::fs::write(&pp, DEFAULT_PROPERTIES)?;
            eprintln!("設定: {} を既定値で作った", pp.display());
        }
        let mut props = parse_properties(DEFAULT_PROPERTIES);
        props.extend(parse_properties(&std::fs::read_to_string(&pp)?));
        let g = |k: &str| props.get(k).cloned().unwrap_or_default();
        let b = |k: &str| g(k) == "true";
        let c = Config {
            root: root.to_path_buf(),
            server_name: g("server-name"),
            gamemode: gamemode_from(&g("gamemode")).unwrap_or(0),
            force_gamemode: b("force-gamemode"),
            difficulty: difficulty_from(&g("difficulty")).unwrap_or(1),
            allow_cheats: b("allow-cheats"),
            max_players: g("max-players").parse().unwrap_or(10),
            online_mode: b("online-mode"),
            allow_list: b("allow-list") || b("white-list"),
            view_distance: g("view-distance").parse().unwrap_or(32),
            default_permission: Permission::parse(&g("default-player-permission-level")).unwrap_or(Permission::Member),
            disable_player_interaction: b("disable-player-interaction"),
            level_seed: seed_from(&g("level-seed")),
            props,
            permissions: RwLock::new(HashMap::new()),
            allowlist: RwLock::new(vec![]),
        };
        c.reload_lists()?;
        Ok(c)
    }

    /// permissions.json と allowlist.json を読み直す（BDS の `permission reload`・`allowlist reload`）。
    pub fn reload_lists(&self) -> std::io::Result<()> {
        let pj = self.root.join("permissions.json");
        if !pj.exists() {
            std::fs::write(&pj, "[]\n")?;
        }
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&pj)?).unwrap_or(serde_json::json!([]));
        let mut perms = HashMap::new();
        for e in v.as_array().into_iter().flatten() {
            if let (Some(p), Some(x)) = (e["permission"].as_str().and_then(Permission::parse), e["xuid"].as_str()) {
                perms.insert(x.to_string(), p);
            }
        }
        *self.permissions.write().unwrap() = perms;
        let aj = self.root.join("allowlist.json");
        if !aj.exists() {
            std::fs::write(&aj, "[]\n")?;
        }
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&aj)?).unwrap_or(serde_json::json!([]));
        let list = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                Some(AllowEntry {
                    name: e["name"].as_str()?.to_string(),
                    xuid: e["xuid"].as_str().unwrap_or("").to_string(),
                    ignores_player_limit: e["ignoresPlayerLimit"].as_bool().unwrap_or(false),
                })
            })
            .collect();
        *self.allowlist.write().unwrap() = list;
        Ok(())
    }

    pub fn permission_of(&self, xuid: &str) -> Permission {
        if xuid.is_empty() {
            return self.default_permission;
        }
        self.permissions.read().unwrap().get(xuid).copied().unwrap_or(self.default_permission)
    }

    /// 権限を変えて permissions.json に書く（既定と同じなら消す）。
    pub fn set_permission(&self, xuid: &str, p: Permission) -> std::io::Result<()> {
        let mut m = self.permissions.write().unwrap();
        if p == self.default_permission {
            m.remove(xuid);
        } else {
            m.insert(xuid.to_string(), p);
        }
        let mut list: Vec<_> = m.iter().map(|(x, p)| serde_json::json!({"permission": p.name(), "xuid": x})).collect();
        list.sort_by(|a, b| a["xuid"].as_str().cmp(&b["xuid"].as_str()));
        write_atomic(&self.root.join("permissions.json"), &serde_json::to_vec_pretty(&list).unwrap())
    }

    /// allowlist に入っているか（名前か xuid）。
    pub fn allowed(&self, name: &str, xuid: &str) -> Option<AllowEntry> {
        self.allowlist
            .read()
            .unwrap()
            .iter()
            .find(|e| (!e.xuid.is_empty() && e.xuid == xuid) || e.name.eq_ignore_ascii_case(name))
            .cloned()
    }

    pub fn allowlist_set(&self, name: &str, add: bool) -> std::io::Result<bool> {
        let mut l = self.allowlist.write().unwrap();
        let had = l.iter().any(|e| e.name.eq_ignore_ascii_case(name));
        if add && !had {
            l.push(AllowEntry { name: name.to_string(), xuid: String::new(), ignores_player_limit: false });
        } else if !add {
            l.retain(|e| !e.name.eq_ignore_ascii_case(name));
        }
        let list: Vec<_> = l
            .iter()
            .map(|e| {
                let mut v = serde_json::json!({"name": e.name, "ignoresPlayerLimit": e.ignores_player_limit});
                if !e.xuid.is_empty() {
                    v["xuid"] = serde_json::json!(e.xuid);
                }
                v
            })
            .collect();
        write_atomic(&self.root.join("allowlist.json"), &serde_json::to_vec_pretty(&list).unwrap())?;
        Ok(add != had)
    }

    /// 入った人の xuid を allowlist に書き足す（BDS も名前で入れた人の xuid を埋める）。
    pub fn allowlist_fill_xuid(&self, name: &str, xuid: &str) {
        let mut changed = false;
        {
            let mut l = self.allowlist.write().unwrap();
            for e in l.iter_mut() {
                if e.xuid.is_empty() && e.name.eq_ignore_ascii_case(name) {
                    e.xuid = xuid.to_string();
                    changed = true;
                }
            }
        }
        if changed {
            let _ = self.allowlist_set("", false);
        }
    }
}

/// 一時ファイルに書いて fsync し、名前を付け替える（落ちても・電源が切れても、前の中身か新しい中身のどちらかが残る）。
/// 一時ファイルの名前は呼ぶたびに変える（同じファイルを 2 つのスレッドが同時に書いても混ざらない）。書けなければ一時ファイルを消す（ディスクが一杯のとき）。
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        crate::world::leveldb::rename_over(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return r;
    }
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(f) = std::fs::File::open(d) {
            let _ = f.sync_all();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn props() {
        let p = parse_properties("a=1\n# c\n b = x y \n");
        assert_eq!(p["a"], "1");
        assert_eq!(p["b"], "x y");
        assert_eq!(seed_from("1"), 1);
        assert_eq!(seed_from("abc"), 96354);
    }
}
