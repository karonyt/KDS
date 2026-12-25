//! Java 用のリソースパック（tools/java-rp/convert.py が統合版の RP から作る）を配る。
//! - 置き場所: KARO_JAVA_RP（zip のパス。既定 java-rp/karo-java-rp.zip）。割り当て表は同じ名前の .map.json。
//! - 配り方: Java の口（KARO_JAVA_PORT）で HTTP も受ける。最初の 4 バイトが "GET " か "HEAD" なら HTTP（Java の handshake は
//!   2 バイト目がパケットの番号 0 なので取り違えない）。URL は handshake でクライアントが使ったホスト名と口から作る
//!   （KARO_JAVA_RP_URL=http://名前:口 で上書きできる。外の CDN に置くなら KARO_JAVA_RP_URL に zip の URL そのもの）。
//! - configuration で RESOURCE_PACK_PUSH（必須にはしない）→ 返事が「読み込めた」まで待つ（net.rs）。
//!   読み込めた人は loaded() が true（フォームをチェストの画面で出す・gui.rs）。
use super::codec::W;
use super::data::JavaData;
use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Mutex, OnceLock};

pub struct Pack {
    /// zip は開いたまま持ち、配るときにファイルから読む（47MB をメモリに持たない。12/7 試験サーバーが MemoryMax 1G に張り付いた）。
    /// 開いた後にファイルが置き換わっても、開いた中身（sha1 と同じもの）を配る
    file: std::fs::File,
    pub size: u64,
    pub sha1: String,
    /// パックの UUID（SHA-1 の先頭 16 バイト。中身が変われば別のパックになる）
    pub id: [u8; 16],
    pub map: serde_json::Value,
}

static PACK: OnceLock<Option<Pack>> = OnceLock::new();
static LOADED: Mutex<Option<HashSet<[u8; 16]>>> = Mutex::new(None);

fn load() -> Option<Pack> {
    let path = std::env::var("KARO_JAVA_RP").unwrap_or_else(|_| "java-rp/karo-java-rp.zip".into());
    if path.is_empty() || path == "0" {
        return None;
    }
    let opened = std::fs::File::open(&path).and_then(|f| {
        // sha1 は 1MB ずつ読んで計算する（まるごと読まない）
        use sha1::Digest;
        use crate::os::ReadAt;
        let size = f.metadata()?.len();
        let mut h = sha1::Sha1::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut off = 0u64;
        while off < size {
            let n = f.read_at(&mut buf, off)?;
            if n == 0 {
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            h.update(&buf[..n]);
            off += n as u64;
        }
        Ok((f, size, h.finalize()))
    });
    let (file, size, h) = match opened {
        Ok(x) => x,
        Err(e) => {
            eprintln!("java: リソースパック {path} を読めない（配らない）: {e}");
            return None;
        }
    };
    let sha1: String = h.iter().map(|b| format!("{b:02x}")).collect();
    let mut id = [0u8; 16];
    id.copy_from_slice(&h[..16]);
    id[6] = (id[6] & 0x0f) | 0x30; // 名前から作った UUID（版 3 の形）
    id[8] = (id[8] & 0x3f) | 0x80;
    let mpath = path.strip_suffix(".zip").map(|p| format!("{p}.map.json")).unwrap_or_else(|| format!("{path}.map.json"));
    let map = std::fs::read(&mpath).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::Value::Null);
    eprintln!("java: リソースパック {path}（{size} バイト・sha1 {sha1}）を配る");
    Some(Pack { file, size, sha1, id, map })
}

pub fn get() -> Option<&'static Pack> {
    PACK.get_or_init(load).as_ref()
}

/// この人のクライアントがパックを読み込めた
pub fn loaded(uuid: &[u8; 16]) -> bool {
    LOADED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(uuid))
}

pub fn set_loaded(uuid: [u8; 16], on: bool) {
    let mut g = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(HashSet::new);
    if on {
        s.insert(uuid);
    } else {
        s.remove(&uuid);
    }
}

/// 地図のほかの人の印を色付きで出してよい（読み込めたパックに色付きの印の絵がある: 割り当て表の mapdeco。java/maps.rs）
pub fn map_deco(uuid: &[u8; 16]) -> bool {
    loaded(uuid) && get().is_some_and(|p| p.map.get("mapdeco").is_some_and(|v| v.as_bool() == Some(true)))
}

/// zip の URL（handshake のホスト名・口から）
pub fn url(p: &Pack, host: &str, port: u16) -> String {
    let file = format!("karo-{}.zip", p.sha1);
    match std::env::var("KARO_JAVA_RP_URL") {
        Ok(u) if u.ends_with(".zip") => u,
        Ok(u) if !u.is_empty() => format!("{}/{file}", u.trim_end_matches('/')),
        _ => {
            // Forge などが付ける "\0FML..." を落とす。IPv6 は [] で囲む
            let h = host.split('\0').next().unwrap_or("").trim_end_matches('.');
            let h = if h.contains(':') && !h.starts_with('[') { format!("[{h}]") } else { h.to_string() };
            format!("http://{h}:{port}/{file}")
        }
    }
}

/// configuration の RESOURCE_PACK_PUSH
pub fn push_packet(data: &JavaData, p: &Pack, url: &str) -> Vec<u8> {
    let mut w = W::packet(data.pid("configuration", "clientbound", "CLIENTBOUND_RESOURCE_PACK_PUSH"));
    w.uuid(&p.id).string(url).string(&p.sha1).bool(false).bool(true);
    w.text("かろEarth の言葉・絵・音を入れます（入れないと名前や画面が統合版と違って見えます）");
    w.finish()
}

/// 返事の action（26.3 ServerboundResourcePackPacket.Action の順）が終わりか・読み込めたか
pub fn action_end(a: i32) -> Option<bool> {
    match a {
        0 => Some(true),               // SUCCESSFULLY_LOADED
        1 | 2 | 5 | 6 | 7 => Some(false), // DECLINED・FAILED_DOWNLOAD・INVALID_URL・FAILED_RELOAD・DISCARDED
        _ => None,                     // ACCEPTED・DOWNLOADED（まだ途中）
    }
}

/// 来た接続が HTTP か（先頭を覗くだけ）
pub fn is_http(s: &TcpStream) -> bool {
    let mut b = [0u8; 4];
    matches!(s.peek(&mut b), Ok(4)) && (&b == b"GET " || &b == b"HEAD")
}

/// HTTP の口: GET /karo-<sha1>.zip だけ返す（それ以外は 404）。1 接続 1 要求で閉じる
pub fn serve_http(s: TcpStream) -> io::Result<()> {
    s.set_read_timeout(Some(std::time::Duration::from_secs(10)))?;
    s.set_write_timeout(Some(std::time::Duration::from_secs(120)))?;
    let mut rd = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    rd.read_line(&mut line)?;
    // 見出しは読み捨てる
    loop {
        let mut h = String::new();
        if rd.read_line(&mut h)? == 0 || h == "\r\n" || h == "\n" {
            break;
        }
    }
    let mut it = line.split_whitespace();
    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let mut s = s;
    let p = get();
    let ok = p.filter(|p| path.split('?').next() == Some(&format!("/karo-{}.zip", p.sha1)));
    match ok {
        Some(p) => {
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nCache-Control: max-age=31536000, immutable\r\nConnection: close\r\n\r\n", p.size)?;
            if method == "GET" {
                use crate::os::ReadAt;
                let mut buf = vec![0u8; 256 * 1024];
                let mut off = 0u64;
                while off < p.size {
                    let n = p.file.read_at(&mut buf, off)?;
                    if n == 0 {
                        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                    }
                    s.write_all(&buf[..n])?;
                    off += n as u64;
                }
            }
        }
        // 中継の行き先のパック（行き先の RESOURCE_PACK_PUSH の URL はこの口を指す。proxy.rs）: 出した行き先から取って返す
        None if path.split('?').next().and_then(|f| f.strip_prefix('/')).and_then(super::proxy::pack_backend).is_some() => {
            let file = path.split('?').next().unwrap_or("").trim_start_matches('/');
            let addr = super::proxy::pack_backend(file).unwrap_or_default();
            let sa: std::net::SocketAddr = std::net::ToSocketAddrs::to_socket_addrs(addr.as_str())?.next().ok_or_else(|| io::Error::other("行き先を引けない"))?;
            let mut up = TcpStream::connect_timeout(&sa, std::time::Duration::from_secs(5))?;
            up.set_read_timeout(Some(std::time::Duration::from_secs(60)))?;
            write!(up, "{method} /{file} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")?;
            io::copy(&mut up, &mut s)?;
        }
        None => {
            let body = b"not found\n";
            write!(s, "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
            if method == "GET" {
                s.write_all(body)?;
            }
        }
    }
    s.flush()
}

// ---------------- 割り当て表（独自アイテム・ブロック・音・パーティクル・ボタンの絵） ----------------

pub struct ItemMap {
    /// 土台のバニラの物（Java の番号）
    pub base: u32,
    pub model: Option<String>,
    pub name: String,
    pub fallback: String,
    pub stack: Option<i32>,
    pub durability: Option<i32>,
    /// 頭にかぶる物で、RP に 3D の item model（display.head）がある（map.json の head_model）。
    /// 防具の見た目（asset_id）の無い equippable を付けて、頭に item model を描かせる
    pub head_model: bool,
}

#[derive(Default)]
pub struct Map {
    pub items: std::collections::HashMap<String, ItemMap>,
    /// 統合版の状態の鍵（data.rs state_key）→ Java の状態
    pub blocks: std::collections::HashMap<String, u32>,
    /// 統合版の音の名前 → Java の音（karo:..）
    pub sounds: std::collections::HashMap<String, String>,
    /// 統合版のパーティクルの名前 → item model（karo:particle/<名前空間>/<名前>）
    pub particles: std::collections::HashMap<String, String>,
    /// 絵の道（textures/...・拡張子なし）→ item model（karo:img/..）
    pub images: std::collections::HashMap<String, String>,
}

static MAP: OnceLock<Map> = OnceLock::new();

fn str_map(v: &serde_json::Value) -> std::collections::HashMap<String, String> {
    v.as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default()
}

/// 割り当て表（パックが無い・読み込めない人にも同じ表。パックが無いときは空）
pub fn map(data: &JavaData) -> &'static Map {
    MAP.get_or_init(|| {
        let Some(p) = get() else { return Map::default() };
        let m = &p.map;
        let mut out = Map { sounds: str_map(&m["sounds"]), particles: str_map(&m["particles"]), images: str_map(&m["images"]), ..Default::default() };
        if let Some(o) = m["blocks"].as_object() {
            out.blocks = o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()? as u32))).collect();
        }
        if let Some(o) = m["items"].as_object() {
            for (k, v) in o {
                let Some(base) = v["base"].as_str().and_then(|b| data.item_of(b, 0)) else { continue };
                out.items.insert(
                    k.clone(),
                    ItemMap {
                        base,
                        model: v["model"].as_str().map(String::from),
                        name: v["name"].as_str().unwrap_or(k).to_string(),
                        fallback: v["fallback"].as_str().unwrap_or(k).to_string(),
                        stack: v["stack"].as_i64().map(|x| x.clamp(1, 99) as i32),
                        durability: v["durability"].as_i64().map(|x| x.clamp(1, i32::MAX as i64) as i32),
                        head_model: v["head_model"].as_bool().unwrap_or(false),
                    },
                );
            }
        }
        out
    })
}

/// 独自ブロックを Java の状態へ（data.rs の表を作ったあと 1 回）。置き場の状態がほかの統合版のブロックに使われていたら当てない
pub fn apply_blocks(from_bedrock: &mut std::collections::HashMap<u32, u32>, blocks: &crate::data::Blocks, data_blocks: &JavaData) {
    let m = map(data_blocks);
    if m.blocks.is_empty() {
        return;
    }
    let used: HashSet<u32> = from_bedrock.values().copied().collect();
    let (mut n, mut clash, mut miss) = (0, 0, 0);
    let mut eg = vec![];
    for b in &blocks.states {
        let key = crate::data::state_key(&b.name, &b.states);
        let Some(&j) = m.blocks.get(&key) else {
            // 表に無い独自ブロックの状態は石になる（変換の states と特性の状態が合っていない）
            if !b.name.starts_with("minecraft:") {
                miss += 1;
                if eg.len() < 3 {
                    eg.push(key);
                }
            }
            continue;
        };
        if used.contains(&j) {
            clash += 1;
            continue;
        }
        from_bedrock.insert(b.network_hash, j);
        n += 1;
    }
    eprintln!("java: リソースパックの独自ブロック {n} 状態を当てた（置き場がほかと重なって当てない {clash}・表に無く石になる {miss}{}）", if eg.is_empty() { String::new() } else { format!(" 例 {}", eg.join(" / ")) });
}

/// 26.3 の DataComponents の番号（equippable・use_effects・food・consumable・use_cooldown）
const EQUIPPABLE: i32 = 32;
const USE_EFFECTS: i32 = 5;
const FOOD: i32 = 23;
const CONSUMABLE: i32 = 24;
const USE_COOLDOWN: i32 = 26;

/// 押している間ずっと使う独自の物（引いて撃つ弓・構える盾。Earth の物は use_duration 72000 秒）。
/// 0.1 秒で使い終わるスキルの道具などは違う
pub(crate) fn held_long(x: &crate::game::bp::item::ItemX) -> bool {
    !x.ammo.is_empty() || x.use_ticks.is_some_and(|t| t >= 20 * 60)
}

/// 独自の物の、使う時間・動き・使っている間の歩く速さ・食べ物の値を部品にする。足した部品の数を返す。
/// 土台（紙・パン）のままだと、弓はクライアントが「引いている」にならないので撃てず、盾は構える動きが出ない。
/// 食べ物は、どれも 1.6 秒で食べ終わったように見える。
/// 0.1 秒などの短い物には付けない: 本物のクライアントは、使う時間が過ぎると 1 つ減らして見せる
fn use_parts(w: &mut W, x: Option<&crate::game::bp::item::ItemX>, food: Option<&(i32, f32, bool, Option<String>, u32)>) -> i32 {
    let ticks = match food {
        Some(f) => f.4,
        // 1 時間（バニラの弓・盾と同じ）
        None if x.is_some_and(held_long) => 72000,
        None => return 0,
    };
    // 統合版の use_animation の番号 → 26.3 の ItemUseAnimation
    let anim = match x.map(|x| x.anim) {
        Some(1) => 1,  // eat
        Some(2) => 2,  // drink
        Some(3) => 3,  // block
        Some(4) => 4,  // bow
        Some(6) => 5,  // spear（トライデントの構え）
        Some(9) => 6,  // crossbow
        Some(10) => 7, // spyglass
        Some(12) => 9, // brush
        _ => 0,
    };
    // 使っている間の音（minecraft:sound_event の番号）: entity.generic.eat 702・entity.generic.drink 701・intentionally_empty 1119
    let sound = match anim {
        1 => 702,
        2 => 701,
        _ => 1119,
    };
    // 秒・動き・音・粒（食べる動きだけ）・使い終わったときの効果（なし。サーバーが付ける）
    w.varint(CONSUMABLE).f32(ticks as f32 / 20.0).varint(anim).varint(sound + 1).bool(anim == 1).varint(0);
    let mut n = 1;
    if let Some(m) = x.and_then(|x| x.move_mod) {
        // 走れるか・使ったときの振動・歩く速さの倍率
        w.varint(USE_EFFECTS).bool(m >= 1.0).bool(true).f32(m);
        n += 1;
    }
    if let Some((nutrition, modifier, always, ..)) = food {
        w.varint(FOOD).varint(*nutrition).f32(*nutrition as f32 * *modifier * 2.0).bool(*always);
        n += 1;
    }
    n
}

/// 独自アイテム → Java の物（土台の番号・数・部品）。表に無い物は None
pub fn item(data: &JavaData, t: &crate::game::items::Tables, st: &crate::game::items::Stack) -> Option<(i32, u8, u32)> {
    let m = map(data).items.get(t.name(st.id))?;
    let mut w = W::new();
    let mut n = 0;
    if let Some(model) = &m.model {
        w.varint(super::comp::ITEM_MODEL).string(model);
        n += 1;
    }
    w.varint(super::comp::ITEM_NAME);
    super::codec::Nbt::Compound(vec![("translate".into(), super::codec::Nbt::Str(m.name.clone())), ("fallback".into(), super::codec::Nbt::Str(m.fallback.clone()))]).write(&mut w.0);
    n += 1;
    if let Some(s) = m.stack {
        w.varint(super::comp::MAX_STACK_SIZE).varint(s);
        n += 1;
    }
    if let Some(d) = m.durability {
        w.varint(super::comp::MAX_DAMAGE).varint(d);
        n += 1;
    }
    n += use_parts(&mut w, crate::game::bp::item::get(t.name(st.id)), t.addon_foods.get(&st.id));
    if let Some((cat, ticks)) = crate::game::bp::item::get(t.name(st.id)).and_then(|x| x.cooldown.as_ref()).filter(|c| c.1 > 0) {
        // 秒・組。組が無いと、待ちの絵は土台の物（紙など）の名前で探すので出ない
        w.varint(USE_COOLDOWN).f32(*ticks as f32 / 20.0).bool(true).string(&super::fx::cooldown_group(cat));
        n += 1;
    }
    if m.head_model {
        // equippable（32）: 頭・着る音（item.armor.equip_leather 73）・防具の見た目なし（→ クライアントは頭に item model を描く）・
        // 画面の覆いなし・誰でも・発射装置で着る・入れ替えできる・傷む・右クリックで着ない・刈れない・刈る音（item.shears.snip 1447）
        w.varint(EQUIPPABLE).varint(5).varint(73 + 1).bool(false).bool(false).bool(false);
        w.bool(true).bool(true).bool(true).bool(false).bool(false).varint(1447 + 1);
        n += 1;
    }
    let c = super::comp::with(super::comp::of(data, t, st), n, &w.0);
    Some((m.base as i32, st.count, c))
}

/// 独自ブロックに当てた Java の状態か（map.json の blocks の値）
pub fn custom_state(data: &JavaData, st: u32) -> bool {
    static SET: OnceLock<std::collections::HashSet<u32>> = OnceLock::new();
    SET.get_or_init(|| map(data).blocks.values().copied().collect()).contains(&st)
}

/// 変わった所と、その隣（6 方向）のうち keep が真の所（重なりなし・変わった所が先）
pub fn with_neighbours(ps: &[[i32; 3]], keep: impl Fn([i32; 3]) -> bool) -> Vec<[i32; 3]> {
    let mut out: Vec<[i32; 3]> = ps.to_vec();
    let mut seen: std::collections::HashSet<[i32; 3]> = ps.iter().copied().collect();
    for p in ps {
        for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
            let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
            if seen.insert(q) && keep(q) {
                out.push(q);
            }
        }
    }
    out
}

/// item_model → 独自アイテム（覚えていない物が返ってきたとき。クリエイティブの一覧から取った物など）
pub fn item_by_model(data: &JavaData, t: &crate::game::items::Tables, model: &str) -> Option<crate::game::items::Stack> {
    static BY_MODEL: OnceLock<std::collections::HashMap<String, String>> = OnceLock::new();
    let by = BY_MODEL.get_or_init(|| map(data).items.iter().filter_map(|(k, v)| Some((v.model.clone()?, k.clone()))).collect());
    let name = by.get(model)?;
    let info = t.by_name(name)?;
    let block = t.item_block(name, 0);
    Some(crate::game::items::Stack { id: info.id, meta: 0, count: 1, block_rid: block, nbt: None, stack_id: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 使う時間の部品: 弓と盾は 1 時間・食べ物は定義の時間・短い道具とふつうの物には付かない
    #[test]
    fn use_parts_by_kind() {
        use crate::game::bp::item::ItemX;
        let read = |x: Option<&ItemX>, f: Option<&(i32, f32, bool, Option<String>, u32)>| {
            let mut w = W::new();
            let n = use_parts(&mut w, x, f);
            (n, w.0)
        };
        assert_eq!(read(None, None), (0, vec![]));
        let tool = ItemX { use_ticks: Some(2), move_mod: Some(0.85), ..Default::default() };
        assert_eq!(read(Some(&tool), None), (0, vec![]));
        let bow = ItemX { ammo: vec!["minecraft:arrow".into()], use_ticks: Some(1_440_000), move_mod: Some(0.35), anim: 4, ..Default::default() };
        let (n, b) = read(Some(&bow), None);
        assert_eq!(n, 2);
        let mut r = super::super::codec::R::new(&b);
        assert_eq!((r.varint().unwrap(), r.f32().unwrap(), r.varint().unwrap(), r.varint().unwrap()), (CONSUMABLE, 3600.0, 4, 1120));
        assert_eq!((r.bool().unwrap(), r.varint().unwrap()), (false, 0));
        assert_eq!((r.varint().unwrap(), r.bool().unwrap(), r.bool().unwrap(), r.f32().unwrap()), (USE_EFFECTS, false, true, 0.35));
        assert_eq!(r.off, b.len());
        let shield = ItemX { use_ticks: Some(1_440_000), anim: 3, ..Default::default() };
        assert!(held_long(&bow) && held_long(&shield) && !held_long(&tool));
        assert_eq!(read(Some(&shield), None).0, 1);
        // ラーメン: 3 秒
        let ramen = ItemX { use_ticks: Some(60), anim: 1, ..Default::default() };
        let (n, b) = read(Some(&ramen), Some(&(10, 0.5, false, None, 60)));
        assert_eq!(n, 2);
        let mut r = super::super::codec::R::new(&b);
        assert_eq!((r.varint().unwrap(), r.f32().unwrap(), r.varint().unwrap(), r.varint().unwrap()), (CONSUMABLE, 3.0, 1, 703));
        assert_eq!((r.bool().unwrap(), r.varint().unwrap()), (true, 0));
        assert_eq!((r.varint().unwrap(), r.varint().unwrap(), r.f32().unwrap(), r.bool().unwrap()), (FOOD, 10, 10.0, false));
        assert_eq!(r.off, b.len());
    }

    #[test]
    fn actions() {
        assert_eq!(action_end(0), Some(true));
        assert_eq!(action_end(3), None);
        assert_eq!(action_end(4), None);
        assert_eq!(action_end(1), Some(false));
    }
}

/// パックと同じフォルダの表（convert.py が zip と一緒に出す entity-models.tsv・entity-skins.tsv・custom-entities.tsv）。
/// 本体に埋め込んだ表（KaroEarth のもの）に足して使う。ロビーなど、別のパックを配る鯖のため（12/9 ロビーの Java でエンティティが出なかった）
pub fn side_table(name: &str) -> String {
    let path = std::env::var("KARO_JAVA_RP").unwrap_or_else(|_| "java-rp/karo-java-rp.zip".into());
    if path == "0" {
        return String::new();
    }
    let dir = std::path::Path::new(&path).parent().map(|d| d.to_path_buf()).unwrap_or_default();
    match std::fs::read_to_string(dir.join(name)) {
        Ok(t) => {
            eprintln!("java: パックの横の表 {name} を読んだ（{} 行）", t.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count());
            t
        }
        Err(_) => String::new(),
    }
}
