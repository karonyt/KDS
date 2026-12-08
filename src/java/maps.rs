//! Java の地図（filled_map）。統合版の地図（game/maps.rs: map_uuid・RGBA の画素・縮尺・印）を Java の形で見せる。
//!
//! - 物: minecraft:filled_map に部品 minecraft:map_id（26.3 の DataComponents の登録順で 48。中身は VarInt）を付ける（comp.rs から呼ぶ）。
//! - 番号: 統合版の map_uuid（i64）→ Java の int。0〜2^30 未満はそのまま（karo-server が作る地図は 1 から順）。
//!   それ以外（BDS から来た負の番号・大きい番号）は 2^30 から順に割り当て、<ワールド>/maps/java_map_ids.txt に残す
//!   （再起動・持ち替えで変わらない。重ならない）。
//! - CLIENTBOUND_MAP_ITEM_DATA（26.3 の ClientboundMapItemDataPacket）:
//!   MapId（VarInt）・縮尺（byte）・固定（bool）・印（Optional<List<MapDecoration>>）・色（Optional<MapPatch>）。
//!   MapDecoration は 種類（VarInt。map_decoration_type の登録順: player 0・player_off_map 6）・x・y・向き（byte）・名前（Optional<Component>）。
//!   MapPatch は 幅（byte。0 = なし）・高さ・x・y・色（VarInt の長さつきバイト列。幅×高さ、行ごと）。
//! - 送るとき: 持ち物（手・左手・防具・カーソル・開いている入れ物）に地図が入った → 全体（128×128）。
//!   中身が変わった（統合版の地図の rev）→ 前に送った色と比べ、変わった所を囲む四角だけ。次元が変わったら（クライアントは地図を忘れる）全部送り直す。
//!   額縁など持ち物の外の地図は `watch` で頼む（frames.rs から）。
//! - 色: 統合版の RGBA → Java の色の番号（基本色 × 4 + 明るさ。26.3 の MapColor・MapColor$Brightness: LOW 180・NORMAL 220・HIGH 255・LOWEST 135）。
//!   統合版の地図は同じ基本色と同じ式で描いている（game/maps.rs の shade）ので、ほとんどは表で引ける。BDS が描いた色など表に無い色は
//!   いちばん近い色を探して覚える。
//! - 位置の印: 統合版と同じ（game/maps.rs の player_marks。map_display_players の地図を手か左手に持っているとき、10 tick ごと）。
//!   本人は白い矢印。ほかの人の色は、リソースパックで色を塗った旗の印（DECO_OTHER）に当てる（パックを読み込めていない人には白）。
use super::codec::W;
use super::data::JavaData;
use crate::game::inventory::Inv;
use crate::game::items::{Stack, Tables};
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

/// 部品 minecraft:map_id の番号（26.3 の DataComponents の登録順）
pub const MAP_ID_COMPONENT: i32 = 48;

/// これより小さい map_uuid は、そのまま Java の番号にする
const DIRECT: i64 = 1 << 30;

/// 印の種類（map_decoration_type の登録順）
const DECO_PLAYER: i32 = 0;
const DECO_PLAYER_OFF_MAP: i32 = 6;
/// 宝の地図の ×（26.3 の登録順: banner_* 16 個（10〜25）の次）
const DECO_RED_X: i32 = 26;

/// ほかの人の色付きの印。Java の map_decoration_type は組み込みで固定（BuiltInRegistries・同期しない）なので種類は足せない。
/// 地図で使わない旗の印（banner_*。26.3 の登録順の番号）の絵を、リソースパック（tools/java-rp/convert.py の mapdeco）で
/// 統合版の色（game/maps.rs の OTHER_COLOURS と同じ並び）で塗った矢印・縁の丸に差し替えて、それに当てる。
/// 並び: 水色・薄い灰・緑・赤・黄・赤紫。絵の名前（assetId）は convert.py の MAP_DECO と同じ。
const DECO_OTHER: [i32; 6] = [19, 18, 15, 24, 14, 12]; // banner_cyan・light_gray・lime・red・yellow・magenta
const DECO_OTHER_OFF_MAP: [i32; 6] = [13, 10, 23, 16, 11, 20]; // banner_light_blue・white・green・pink・orange・purple

// ---------------- 番号 ----------------

#[derive(Default)]
struct Ids {
    loaded: bool,
    path: Option<PathBuf>,
    by_uuid: HashMap<i64, i32>,
    next: i64,
}

static IDS: LazyLock<Mutex<Ids>> = LazyLock::new(|| Mutex::new(Ids::default()));

impl Ids {
    fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.next = DIRECT;
        // game/maps.rs の Store と同じ所（<KARO_WORLD>/maps）
        self.path = std::env::var("KARO_WORLD").ok().map(|w| PathBuf::from(w).join("maps").join("java_map_ids.txt"));
        let Some(p) = &self.path else { return };
        let Ok(text) = std::fs::read_to_string(p) else { return };
        for line in text.lines() {
            let mut it = line.split('\t');
            let (Some(a), Some(b)) = (it.next(), it.next()) else { continue };
            let (Ok(u), Ok(j)) = (a.trim().parse::<i64>(), b.trim().parse::<i32>()) else { continue };
            if (j as i64) < DIRECT {
                continue;
            }
            self.by_uuid.insert(u, j);
            self.next = self.next.max(j as i64 + 1);
        }
    }

    fn save(&self) {
        let Some(p) = &self.path else { return };
        let mut rows: Vec<(&i64, &i32)> = self.by_uuid.iter().collect();
        rows.sort_by_key(|r| *r.1);
        let mut s = String::with_capacity(rows.len() * 24);
        for (u, j) in rows {
            s.push_str(&format!("{u}\t{j}\n"));
        }
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = crate::config::write_atomic(p, s.as_bytes()) {
            eprintln!("Java の地図: 番号の表を書けない: {e}");
        }
    }
}

/// 統合版の map_uuid → Java の地図の番号（重ならない・変わらない）
pub fn java_id(uuid: i64) -> i32 {
    if (0..DIRECT).contains(&uuid) {
        return uuid as i32;
    }
    let mut g = IDS.lock().unwrap_or_else(|e| e.into_inner());
    g.load();
    if let Some(&j) = g.by_uuid.get(&uuid) {
        return j;
    }
    if g.next > i32::MAX as i64 {
        return 0;
    }
    let j = g.next as i32;
    g.next += 1;
    g.by_uuid.insert(uuid, j);
    g.save();
    j
}

/// 描いた地図なら map_uuid
pub fn uuid_of(t: &Tables, st: &Stack) -> Option<i64> {
    if t.name(st.id) != "minecraft:filled_map" {
        return None;
    }
    crate::game::maps::uuid_of(st)
}

/// 物の部品に足す map_id（comp.rs から。描いた地図でなければ None）
pub fn component(t: &Tables, st: &Stack) -> Option<i32> {
    uuid_of(t, st).map(java_id)
}

// ---------------- 色 ----------------

/// 26.3 の MapColor（番号順。0 は NONE）
const MAP_COLOR: [u32; 62] = [
    0, 8368696, 16247203, 13092807, 16711680, 10526975, 10987431, 31744, 16777215, 10791096, 9923917, 7368816, 4210943, 9402184, 16776437, 14188339, 11685080, 6724056, 15066419, 8375321, 15892389,
    5000268, 10066329, 5013401, 8339378, 3361970, 6704179, 6717235, 10040115, 1644825, 16445005, 6085589, 4882687, 55610, 8476209, 7340544, 13742497, 10441252, 9787244, 7367818, 12223780, 6780213,
    10505550, 3746083, 8874850, 5725276, 8014168, 4996700, 4993571, 5001770, 9321518, 2430480, 12398641, 9715553, 6035741, 1474182, 3837580, 5647422, 1356933, 6579300, 14200723, 8365974,
];
/// 明るさ（MapColor$Brightness の順: LOW・NORMAL・HIGH・LOWEST）
const BRIGHT: [u32; 4] = [180, 220, 255, 135];

/// Java の色の番号 → RGB（統合版の画素と同じ並び: R | G<<8 | B<<16）
fn rgb_of(packed: u8) -> u32 {
    let base = MAP_COLOR[(packed >> 2) as usize % 62];
    let m = BRIGHT[(packed & 3) as usize];
    let f = |v: u32| (v & 0xff) * m / 255;
    f(base >> 16) | (f(base >> 8) << 8) | (f(base) << 16)
}

/// 統合版の画素（RGBA）→ Java の色の番号。表（ちょうど同じ色）とキャッシュ（近い色）
struct Palette {
    exact: HashMap<u32, u8>,
    near: Mutex<HashMap<u32, u8>>,
}

static PALETTE: LazyLock<Palette> = LazyLock::new(|| {
    let mut exact = HashMap::new();
    for p in 4..(62u32 * 4) {
        exact.entry(rgb_of(p as u8)).or_insert(p as u8);
    }
    Palette { exact, near: Mutex::new(HashMap::new()) }
});

pub fn colour(c: u32) -> u8 {
    // 透明（描いていない）
    if c >> 24 < 128 {
        return 0;
    }
    let rgb = c & 0x00ff_ffff;
    let p = &*PALETTE;
    if let Some(&v) = p.exact.get(&rgb) {
        return v;
    }
    let mut near = p.near.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&v) = near.get(&rgb) {
        return v;
    }
    let (r, g, b) = ((rgb & 0xff) as i32, ((rgb >> 8) & 0xff) as i32, ((rgb >> 16) & 0xff) as i32);
    let mut best = (i32::MAX, 0u8);
    for q in 4..(62u32 * 4) {
        let o = rgb_of(q as u8);
        let (dr, dg, db) = (r - (o & 0xff) as i32, g - ((o >> 8) & 0xff) as i32, b - ((o >> 16) & 0xff) as i32);
        let d = dr * dr + dg * dg + db * db;
        if d < best.0 {
            best = (d, q as u8);
        }
    }
    if near.len() > 65536 {
        near.clear();
    }
    near.insert(rgb, best.1);
    best.1
}

/// 128×128 の RGBA → Java の色の番号
pub fn convert(colors: &[u32]) -> Vec<u8> {
    colors.iter().map(|&c| colour(c)).collect()
}

// ---------------- パケット ----------------

/// 地図の印（Java の形）
pub struct JDeco {
    pub kind: i32,
    pub x: i8,
    pub y: i8,
    pub rot: u8,
}

/// CLIENTBOUND_MAP_ITEM_DATA。patch = (x, y, 幅, 高さ, 色（幅×高さ、行ごと）)
pub fn data_packet(data: &JavaData, jid: i32, scale: u8, locked: bool, decos: Option<&[JDeco]>, patch: Option<(u8, u8, u8, u8, &[u8])>) -> W {
    static P: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    let mut w = W::packet(*P.get_or_init(|| data.pid("play", "clientbound", "CLIENTBOUND_MAP_ITEM_DATA")));
    w.varint(jid).u8(scale.min(4)).bool(locked);
    match decos {
        Some(list) => {
            w.bool(true).varint(list.len() as i32);
            for d in list {
                w.varint(d.kind).i8(d.x).i8(d.y).u8(d.rot & 15).bool(false);
            }
        }
        None => {
            w.bool(false);
        }
    }
    match patch {
        Some((x, y, wd, ht, px)) if wd > 0 && ht > 0 => {
            w.u8(wd).u8(ht).u8(x).u8(y).byte_array(px);
        }
        _ => {
            w.u8(0);
        }
    }
    w
}

/// 前に送った色と比べて、変わった所を囲む四角（x, y, 幅, 高さ）。変わっていなければ None
fn diff_rect(old: &[u8], new: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let (mut x0, mut y0, mut x1, mut y1) = (128usize, 128usize, 0usize, 0usize);
    for y in 0..128 {
        let (a, b) = (&old[y * 128..y * 128 + 128], &new[y * 128..y * 128 + 128]);
        if a == b {
            continue;
        }
        for x in 0..128 {
            if a[x] != b[x] {
                x0 = x0.min(x);
                x1 = x1.max(x);
            }
        }
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    (x0 <= x1).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

fn patch_of(px: &[u8], (x, y, wd, ht): (usize, usize, usize, usize)) -> Vec<u8> {
    let mut out = Vec::with_capacity(wd * ht);
    for row in y..y + ht {
        out.extend_from_slice(&px[row * 128 + x..row * 128 + x + wd]);
    }
    out
}

/// 地図の全体（128×128）を 1 つのパケットにする（額縁などで今すぐ送りたいとき）
pub fn full_packet(data: &JavaData, shared: &Shared, uuid: i64) -> Option<W> {
    let v = crate::game::maps::view(shared, uuid, 0)?;
    let px = convert(v.colors.as_deref()?);
    Some(data_packet(data, java_id(uuid), v.scale, v.locked, None, Some((0, 0, 128, 128, &px))))
}

// ---------------- 人ごとの送った物 ----------------

struct Sent {
    rev: u64,
    scale: u8,
    locked: bool,
    px: Vec<u8>,
}

#[derive(Default)]
struct Viewer {
    dim: i32,
    seen: u64,
    sent: HashMap<i64, Sent>,
    /// 持ち物の外で見ている地図（額縁など）: map_uuid → 最後に頼まれた tick
    watch: HashMap<i64, u64>,
}

static VIEWERS: LazyLock<Mutex<HashMap<u64, Viewer>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// 持ち物の外の地図（額縁の中など）を、その人へ送り続けるよう頼む（runtime id・map_uuid）。
/// 頼まれなくなって 10 秒たつと、変わっても送らない。
pub fn watch(rid: u64, uuid: i64, tick: u64) {
    let mut g = VIEWERS.lock().unwrap_or_else(|e| e.into_inner());
    g.entry(rid).or_default().watch.insert(uuid, tick);
}

/// 毎 tick（play.rs の sync から）。持ち物の地図と頼まれた地図を送る。
/// coloured: ほかの人の印を色付きにする（色付きの絵の入ったリソースパックをクライアントが読み込めたとき。play.rs が決める）
pub fn sync(s: &Session, sessions: &HashMap<ConnId, Session>, shared: &Shared, data: &JavaData, tick: u64, coloured: bool, send: &mut dyn FnMut(W)) {
    let t = &shared.tables;
    let inv = &s.inv;
    // 持ち物の地図（手・左手を先に）
    let mut hands: Vec<(i64, bool)> = vec![];
    for st in [inv.held(), inv.get(Inv::Offhand, 0)].into_iter().flatten() {
        if let Some(u) = uuid_of(t, st) {
            let players = st.nbt.as_ref().and_then(|n| n.int("map_display_players")).unwrap_or(0) != 0;
            hands.push((u, players));
        }
    }
    let mut want: Vec<i64> = hands.iter().map(|h| h.0).collect();
    for k in [Inv::Main, Inv::Offhand, Inv::Armor, Inv::Ui, Inv::Opened] {
        for st in inv.slots(k).iter().flatten() {
            if let Some(u) = uuid_of(t, st) {
                if !want.contains(&u) {
                    want.push(u);
                }
            }
        }
    }
    let mut g = VIEWERS.lock().unwrap_or_else(|e| e.into_inner());
    if tick % 1200 == 0 {
        g.retain(|_, v| v.seen + 200 > tick);
    }
    let v = g.entry(s.runtime_id).or_default();
    v.seen = tick;
    if v.dim != s.dim {
        // 次元が変わるとクライアントは地図を忘れる
        v.dim = s.dim;
        v.sent.clear();
    }
    v.watch.retain(|_, at| *at + 200 > tick);
    for &u in v.watch.keys() {
        if !want.contains(&u) {
            want.push(u);
        }
    }
    // 新しく入った地図はすぐ、ほかは 5 tick ごとに変わったか見る
    let check_all = (tick + s.runtime_id) % 5 == 0;
    for &u in &want {
        let known = v.sent.get(&u);
        if known.is_some() && !check_all {
            continue;
        }
        let since = known.map(|k| k.rev).unwrap_or(0);
        let Some(view) = crate::game::maps::view(shared, u, since) else { continue };
        let jid = java_id(u);
        let Some(colors) = view.colors else {
            continue;
        };
        let px = convert(&colors);
        match v.sent.get_mut(&u) {
            Some(k) if k.scale == view.scale && k.locked == view.locked => {
                if let Some(r) = diff_rect(&k.px, &px) {
                    let part = patch_of(&px, r);
                    send(data_packet(data, jid, view.scale, view.locked, None, Some((r.0 as u8, r.1 as u8, r.2 as u8, r.3 as u8, &part))));
                }
                k.rev = view.rev;
                k.px = px;
            }
            _ => {
                send(data_packet(data, jid, view.scale, view.locked, None, Some((0, 0, 128, 128, &px))));
                v.sent.insert(u, Sent { rev: view.rev, scale: view.scale, locked: view.locked, px });
            }
        }
    }
    drop(g);
    // 位置の印（統合版と同じ: 10 tick ごと、map_display_players の地図を手か左手に持っているとき）
    if tick % 10 == 0 {
        for &(u, players) in &hands {
            if !players {
                continue;
            }
            let Some(m) = crate::game::maps::view(shared, u, u64::MAX) else { continue };
            let Some(decos) = decorations(shared, u, s.runtime_id, sessions, coloured) else { continue };
            send(data_packet(data, java_id(u), m.scale, m.locked, Some(&decos), None));
        }
    }
}

/// 人の印（統合版と同じ: game/maps.rs の player_marks で位置・種類・色を決め、Java の種類へ当てる）。
/// 見る人自身は白い矢印（player・player_off_map）。ほかの人は coloured なら色付き（DECO_OTHER）、でなければ白。
/// 向きは Java では印に入れないと回らないので、その人の向き（yaw）から（縁の丸は 0）。
fn decorations(shared: &Shared, uuid: i64, viewer: u64, sessions: &HashMap<ConnId, Session>, coloured: bool) -> Option<Vec<JDeco>> {
    let marks = crate::game::maps::player_marks(shared, uuid, viewer, sessions)?;
    let yaw: HashMap<i64, f32> = sessions.values().map(|p| (p.runtime_id as i64, p.yaw)).collect();
    let mut out = Vec::with_capacity(marks.len().min(64));
    for d in marks.iter().take(64) {
        // ブロックの位置の印（宝の地図の ×）
        if d.pos.is_some() {
            if d.kind == crate::game::maps::KIND_TREASURE_X {
                out.push(JDeco { kind: DECO_RED_X, x: d.x, y: d.y, rot: d.rot });
            }
            continue;
        }
        let inside = d.kind == 0;
        let other = (d.uid as u64 != viewer).then(|| crate::game::maps::OTHER_COLOURS.iter().position(|&c| c == d.color)).flatten();
        let kind = match (coloured, other, inside) {
            (true, Some(i), true) => DECO_OTHER[i],
            (true, Some(i), false) => DECO_OTHER_OFF_MAP[i],
            (_, _, true) => DECO_PLAYER,
            (_, _, false) => DECO_PLAYER_OFF_MAP,
        };
        let rot = if inside { yaw.get(&d.uid).map(|y| ((y.rem_euclid(360.0) * 16.0 / 360.0 + 0.5) as i32 & 15) as u8).unwrap_or(0) } else { 0 };
        out.push(JDeco { kind, x: d.x, y: d.y, rot });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_round_trip() {
        // 統合版の shade と同じ式の色は、同じ番号へ戻る
        for p in 4..(62u32 * 4) {
            let c = rgb_of(p as u8) | 0xff00_0000;
            assert_eq!(rgb_of(colour(c)), c & 0xffffff, "{p}");
        }
        assert_eq!(colour(0), 0);
        // 草（1）の NORMAL: 127,178,56 × 220/255
        assert_eq!(colour(0xff00_0000 | (127 * 220 / 255) | ((178 * 220 / 255) << 8) | ((56 * 220 / 255) << 16)), 5);
    }

    #[test]
    fn rect() {
        let a = vec![0u8; 128 * 128];
        let mut b = a.clone();
        assert_eq!(diff_rect(&a, &b), None);
        b[3 * 128 + 10] = 5;
        b[7 * 128 + 2] = 5;
        assert_eq!(diff_rect(&a, &b), Some((2, 3, 9, 5)));
    }

    #[test]
    fn ids_direct() {
        assert_eq!(java_id(5), 5);
    }
}
