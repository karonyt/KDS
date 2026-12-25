//! BDS と同じ設定ファイル: server.properties・permissions.json・allowlist.json。
//! 置き場所は KARO_ROOT（既定はカレントフォルダ）。無ければ BDS と同じ既定値で作る。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// オペレーターのコマンドの段（server.properties の op-permission-level。BDS と同じく既定 1＝GameDirectors）。
/// BDS 1.26.70.3 で確かめた: 2 にすると UpdateAbilities のコマンドの権限が 2 になり、Admin の独自コマンド（makecountry:get）が一覧に出て打てる。
/// 1 のままなら commands.generic.error.permissions。Earth は 2（12/14 KDS が読んでいなかったので /get が使えなかった）
static OP_LEVEL: AtomicU8 = AtomicU8::new(1);

pub fn op_level() -> u8 {
    OP_LEVEL.load(Ordering::Relaxed)
}

/// BDS の server.properties の既定値（karo-server が読むもの）。
const DEFAULT_PROPERTIES: &str = "\
server-name=KaroServer
server-port=19132
# Java 版も受ける（Geyser と同じく統合版と同じ番号で: UDP は統合版、TCP は最初のバイトで Java と /v1/join を見分ける）
# java-port を空か server-port と同じにすると同じ口、別の番号にすると Java だけ別の口。環境変数 KARO_JAVA_PORT がいちばん強い
java-enabled=false
java-port=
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
client-side-chunk-generation-enabled=false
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
    /// client-side-chunk-generation-enabled（BDS と同じ名前。true なら Publisher に SavedChunks を載せる）
    pub client_side_chunk_generation: bool,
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
                    eprintln!("karo-server: server-udp-ports の外と中の番号が違う（{v}）。中の {udp:?} で受け、外の {:?} を知らせる", first(f[1]));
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

    /// server-udp-ports=<公開 IP>:<外>:<中> の「外」の最初の番号（外と中が同じなら None）
    pub fn public_udp_from_props(&self) -> Option<u16> {
        let v = self.props.get("server-udp-ports").map(|v| v.trim()).filter(|v| !v.is_empty())?;
        let f: Vec<&str> = v.split(':').collect();
        if f.len() != 3 {
            return None;
        }
        let first = |r: &str| r.split('-').next().and_then(|x| x.trim().parse::<u16>().ok());
        let (outer, inner) = (first(f[1])?, first(f[2])?);
        (outer != inner).then_some(outer)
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
            client_side_chunk_generation: b("client-side-chunk-generation-enabled"),
            level_seed: seed_from(&g("level-seed")),
            props,
            permissions: RwLock::new(HashMap::new()),
            allowlist: RwLock::new(vec![]),
        };
        OP_LEVEL.store(c.props.get("op-permission-level").and_then(|v| v.trim().parse::<u8>().ok()).unwrap_or(1).min(4), Ordering::Relaxed);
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

/// server.properties にも書ける KDS の設定（環境変数の名前）。書き方は KARO_ を取って小文字にし、_ を - にする
/// （例: KARO_WORLDGEN_THREADS → worldgen-threads=8）。環境変数があればそちらが勝つ。
/// KARO_ROOT（server.properties の場所）と KARO_LOG_STYLE（読む前にログを始める）は環境変数だけ（12/8 かろん「環境変数で設定する系も server.properties から」）。
pub const ENV_KEYS: &[&str] = &[
    "KARO_COMMANDS_FILE",
    "KARO_KDS_LOG",
    "KARO_LOG_REPEAT",
    "KARO_EXTRA_PROTOCOLS",
    "KARO_ADVERTISE_PROTOCOL",
    "KARO_ADVERTISE_VERSION",
    "KARO_ADDON_CHUNKS",
    "KARO_ADDON_OFF",
    "KARO_ADDON_ROOT",
    "KARO_ADDON_SHARED",
    "KARO_ADDON_WORLD",
    "KARO_ALLOW_ANON",
    "KARO_BDS_ENHANCER",
    "KARO_BEFORE_PROF",
    "KARO_BIOME",
    "KARO_BP_DIRS",
    "KARO_BP_LIST",
    "KARO_BP_SORT",
    "KARO_PEER_BIND",
    "KARO_RP_LIST",
    "KARO_GATE_PORTS",
    "KARO_CB_OPEN",
    "KARO_CHUNK_CACHE_MB",
    "KARO_CURE_TICKS",
    "KARO_DEBUG",
    "KARO_DIM",
    "KARO_DRAGON_PERCH",
    "KARO_DRAGON_STRAFE",
    "KARO_DUMP_CRAFTING",
    "KARO_DUMP_FULL",
    "KARO_ECHO",
    "KARO_ENH_ANY_XUID",
    "KARO_ENT_FINE",
    "KARO_EXPORT_PREPARE_ONLY",
    "KARO_FEATURE_ORDER",
    "KARO_GATE",
    "KARO_GATE_JAVA",
    "KARO_GATE_SERVERS",
    "KARO_GATE_SERVER_COMMAND",
    "KARO_GATE_TRANSFER_MAP",
    "KARO_GEYSER_API",
    "KARO_GEYSER_WS",
    "KARO_GOLEM_FLOWER",
    "KARO_HASH_DUMP",
    "KARO_HOP_STATS",
    "KARO_IPV6",
    "KARO_ITEM_CARRY",
    "KARO_JAVA_AUDIT",
    "KARO_JAVA_DEBUG",
    "KARO_JAVA_DUMP",
    "KARO_JAVA_FX_TABLE",
    "KARO_JAVA_FX_TEXT",
    "KARO_JAVA_OFFLINE",
    "KARO_JAVA_PARTICLE_MODELS",
    "KARO_JAVA_PORT",
    "KARO_JAVA_PREFIX",
    "KARO_JAVA_RP",
    "KARO_JAVA_RP_URL",
    "KARO_JAVA_SESSION_URL",
    "KARO_JAVA_TRANSFER",
    "KARO_JAVA_TRANSFER_PORT",
    "KARO_JAVA_PROXY",
    "KARO_JAVA_PROXY_MAP",
    "KARO_JAVA_BACKEND",
    "KARO_JAVA_FORWARD_SECRET",
    "KARO_JUKEBOX_TICKS",
    "KARO_WORLD_MIN_Y",
    "KARO_WORLD_MAX_Y",
    "KARO_LOOT_LOG",
    "KARO_MAP_LOCATE_SYNC",
    "KARO_MEM_TRACE",
    "KARO_MOB_STATS",
    "KARO_MOB_HEAVY_MS",
    "KARO_NET_PER_IP",
    "KARO_NEWMOB_FAST",
    "KARO_OFFLINE",
    "KARO_ONLY_PRESENT",
    "KARO_ORE_BACKFILL_END",
    "KARO_ORE_BACKFILL_NETHER",
    "KARO_PACK_DIRS",
    "KARO_PACK_URL",
    "KARO_PATROL_TICKS",
    "KARO_PERF_STATS",
    "KARO_PHANTOM_TICKS",
    "KARO_PORT",
    "KARO_PREGEN",
    "KARO_RECIPES_EARLY",
    "KARO_PUSH_STATS",
    "KARO_PROTO_CACHE",
    "KARO_PUBLIC_IP",
    "KARO_PUBLIC_UDP_PORT",
    "KARO_RESTOCK_TICKS",
    "KARO_RS_DEBUG",
    "KARO_ROD_PASS_PLAYERS",
    "KARO_TEST_TRAP",
    "KARO_RS_STATS",
    "KARO_SCRIPT_CACHE",
    "KARO_SCRIPTS",
    "KARO_SCRIPT_BLOCK_TICK",
    "KARO_SCRIPT_CMDLOG",
    "KARO_SCRIPT_GC_YOUNG",
    "KARO_SCRIPT_HTTP",
    "KARO_SCRIPT_HTTP_TO",
    "KARO_SCRIPT_JS_DIR",
    "KARO_SCRIPT_MISSING_DUMP",
    "KARO_SCRIPT_NET_ALLOW",
    "KARO_SCRIPT_PROF",
    "KARO_SCRIPT_REPLACE",
    "KARO_SCRIPT_SHARE",
    "KARO_SCRIPT_STATS",
    "KARO_SCRIPT_WS_MAX",
    "KARO_SCRIPT_WS_TO",
    "KARO_SCULK_DEBUG",
    "KARO_SINCE_REST",
    "KARO_SKINS",
    "KARO_SKIN_CACHE",
    "KARO_REGIONS",
    "KARO_LOCK_STATS",
    "KARO_SKIN_TEST_XUIDS",
    "KARO_SKIN_TEXTURE_HOSTS",
    "KARO_SKIN_UPLOAD",
    "KARO_SKIN_UPLOAD_UNVERIFIED",
    "KARO_STRICT_CRAFT",
    "KARO_STRUCTURES",
    "KARO_TICK_WORLD",
    "KARO_SUBCHUNK",
    "KARO_BLOBCACHE",
    "KARO_TEST_CRASH_IN_SAVE",
    "KARO_TICK_STATS",
    "KARO_TICK_TRACE",
    "KARO_TRADER_FAST",
    "KARO_TRADE_EXP",
    "KARO_TRANSFER",
    "KARO_TRUSTED_PROXY",
    "KARO_UDP_PORT",
    "KARO_VANILLA_DIR",
    "KARO_VLIFE_FAST",
    "KARO_WORLD",
    "KARO_WORLDGEN",
    "KARO_WORLDGEN_DATA",
    "KARO_WORLDGEN_DIMS",
    "KARO_WORLDGEN_THREADS",
    "KARO_BLOCK_READ_MEMO",
    "KARO_BREAKLOG",
    "KARO_CHUNKMAP_TAGS",
    "KARO_CHUNK_PER_TICK",
    "KARO_CHUNK_READERS",
    "KARO_DENIABLE",
    "KARO_INTERACT_LOG",
    "KARO_ITEM_DP_SAMPLE",
    "KARO_KEVENTS_PROF",
    "KARO_KEY",
    "KARO_LOCATE_MS",
    "KARO_LOG_FILE",
    "KARO_NATURAL_LIGHTNING",
    "KARO_NET_TRACE",
    "KARO_PEER_TOKEN",
    "KARO_PEER_URL",
    "KARO_PVP_REQUIRE_TAG",
    "KARO_RS_DUMP",
    "KARO_RS_PRESS",
    "KARO_SEAT_ENT",
    "KARO_SLOW_TICK_MS",
    "KARO_TEST_LIGHTNING",
    "KARO_TEST_WORLD",
];

/// server.properties から入れた環境変数の名前（カンマ区切り）。入れ替えのあとの本体がこれを見て、前の分を消してから読み直す
/// （KARO_ で始めない: ENV_KEYS の検査と server.properties のキーにならないように）
pub const PROPS_ENV_MARK: &str = "KDS_PROPS_ENV";

/// KARO_WORLDGEN_THREADS → worldgen-threads
pub fn prop_key_of(env: &str) -> String {
    env.trim_start_matches("KARO_").to_ascii_lowercase().replace('_', "-")
}

impl Config {
    /// server.properties に書いた KDS の設定を、環境変数として入れる（起動のはじめ、スレッドを作る前に呼ぶ）。
    /// 環境変数が既にあれば変えない。返すのは入れたものの (キー, 環境変数)
    pub fn apply_env_from_props(&self) -> Vec<(String, &'static str)> {
        // 前の本体が server.properties から入れたもの（SIGUSR1 の入れ替えで環境ごと引き継がれる）は消してから読み直す。
        // 12/21 Earth で world-max-y を消して入れ替えても、前の本体が入れた KARO_WORLD_MAX_Y=495 が残って効かなかった。
        if let Ok(prev) = std::env::var(PROPS_ENV_MARK) {
            for k in prev.split(',').filter(|k| ENV_KEYS.contains(k)) {
                // SAFETY: main の最初（ほかのスレッドを起こす前）だけで呼ぶ
                unsafe { std::env::remove_var(k) };
            }
        }
        let mut done = vec![];
        for &env in ENV_KEYS {
            let key = prop_key_of(env);
            let Some(v) = self.props.get(&key) else { continue };
            // 高さは server.properties をいつも優先する（unit では決めていない）。印を付けない前の本体（12/21 4:33 の 067ac2c5）が
            // 入れた KARO_WORLD_MAX_Y=319 が入れ替えで残り、495 にできなかったため
            let height = matches!(env, "KARO_WORLD_MIN_Y" | "KARO_WORLD_MAX_Y");
            if std::env::var_os(env).is_some() && !height {
                continue;
            }
            // SAFETY: main の最初（ほかのスレッドを起こす前）だけで呼ぶ
            unsafe { std::env::set_var(env, v) };
            done.push((key, env));
        }
        let mark: Vec<&str> = done.iter().map(|d| d.1).collect();
        // SAFETY: 同上
        unsafe { std::env::set_var(PROPS_ENV_MARK, mark.join(",")) };
        crate::console::refresh_kds_log();
        done
    }
}

#[cfg(test)]
mod env_keys_tests {
    /// ソースで読んでいる KARO_ の名前が、全部 ENV_KEYS にあるか（足し忘れると server.properties から設定できない）。KARO_WARM は入れ替えのとき本体が子に渡すだけなので、設定にはしない
    #[test]
    fn all_env_listed() {
        let mut missing = std::collections::BTreeSet::new();
        let mut stack = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let Ok(t) = std::fs::read_to_string(&p) else { continue };
                let b = t.as_bytes();
                let mut i = 0;
                while let Some(off) = t[i..].find("KARO_") {
                    let s = i + off;
                    let mut e = s + 5;
                    while e < b.len() && (b[e].is_ascii_uppercase() || b[e].is_ascii_digit() || b[e] == b'_') {
                        e += 1;
                    }
                    let name = &t[s..e];
                    if name.len() > 5 && !name.ends_with('_') && name != "KARO_ROOT" && name != "KARO_LOG_STYLE" && name != "KARO_WARM" && !super::ENV_KEYS.contains(&name) {
                        missing.insert(name.to_string());
                    }
                    i = e;
                }
            }
        }
        assert!(missing.is_empty(), "ENV_KEYS に無い: {missing:?}");
    }
}
