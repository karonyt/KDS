//! チート対策（BDS の server-authoritative-movement・server-authoritative-block-breaking・
//! entity-attack-range・packetlimitconfig.json に当たるものと、よくある不正）。
//!
//! 考え方: 誤検知で正当な人を戻さないことを最優先にする。1 回の外れでは罰しない
//! （点数を貯め、BDS の player-movement-* の考え方で、続いたときだけ戻す・取り消す）。
//! 検知したら 1 行のログ（`不正: 名前 種類 値`）。回数が多ければ `運営へ:` の行と、
//! take_reports() で取り出せる控え（今はログだけ。本番の Core や Discord にはつながない）。
//!
//! server.properties（項目ごとに enforce / observe / disabled。observe はログだけ）:
//! - karo-anticheat（全体の既定。既定 enforce）
//! - karo-anticheat-movement（速すぎる・瞬間移動）・karo-anticheat-flight（飛ぶ）・karo-anticheat-phase（壁抜け）
//! - karo-anticheat-block（届かない・速すぎる破壊・空気や見えない所への設置）
//! - karo-anticheat-attack（届かない攻撃・速すぎる連打・自分を殴る）
//! - karo-anticheat-killaura（点数制。既定 observe）
//! - karo-anticheat-inventory（持っていない物・クリエイティブの物・不正な数・エンチャントの上限・クラフトの材料）
//! - karo-anticheat-packets（パケットの数と大きさ。packetlimitconfig.json も読む）
//! - karo-anti-xray（true/false。既定 true）・karo-anti-xray-blocks（足す鉱石。`mc:*_ore` のように * を使える。行動パックの生成ルールが置く鉱石は書かなくても隠す）
//! - BDS と同じ名前: player-movement-score-threshold（20）・player-movement-distance-threshold（0.3）・
//!   player-movement-duration-threshold-in-ms（500）・player-position-acceptance-threshold（0.5）・
//!   server-authoritative-movement-strict・server-authoritative-block-breaking（true）・
//!   server-authoritative-block-breaking-pick-range-scalar（1.5）・server-authoritative-entity-attack-range-tolerance（0.5）・
//!   player-movement-action-direction-threshold（0.85）
//! - karo-anticheat-report-count（10）・karo-anticheat-report-window（60 秒）・karo-anticheat-cps（20）・
//!   karo-anticheat-killaura-threshold（12）

pub mod blockcls;
pub mod blocks;
pub mod combat;
pub mod items;
pub mod movement;
pub mod packets;
pub mod pushline;
pub mod live;

use super::session::{Session, Shared};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Observe,
    Enforce,
}

impl Mode {
    fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "enforce" | "true" | "on" | "1" | "server-auth" | "server-auth-with-rewind" => Some(Mode::Enforce),
            "observe" | "log" | "warn" => Some(Mode::Observe),
            "disabled" | "false" | "off" | "0" | "client-auth" => Some(Mode::Off),
            _ => None,
        }
    }
    pub fn on(self) -> bool {
        self != Mode::Off
    }
    pub fn enforce(self) -> bool {
        self == Mode::Enforce
    }
}

pub struct Cfg {
    pub movement: Mode,
    pub flight: Mode,
    pub phase: Mode,
    /// スクリプトが取り消したブロック（ドアを開ける・壊す）を、予測で開いた/消えた間に通り抜けるのを戻す
    pub cancel_phase: Mode,
    pub block: Mode,
    pub attack: Mode,
    pub killaura: Mode,
    pub inventory: Mode,
    pub packets: Mode,
    pub xray: bool,
    pub xray_extra: Vec<String>,
    /// BDS player-movement-score-threshold（何回続いたら戻すか）
    pub score_threshold: f32,
    /// BDS player-movement-distance-threshold（ずれとみなす量）
    pub distance_threshold: f32,
    /// BDS player-movement-duration-threshold-in-ms（ずれが続いてよい時間）
    pub duration_ticks: u64,
    /// BDS player-position-acceptance-threshold（1 tick あたりの許し）
    pub acceptance: f32,
    pub strict: bool,
    /// サーバーが壊す時間を数える（server-authoritative-block-breaking）
    pub break_time: bool,
    pub pick_range_scalar: f32,
    pub attack_tolerance: f32,
    pub direction_threshold: f32,
    pub report_count: u32,
    pub report_window: u64,
    pub cps: u32,
    pub killaura_threshold: f32,
}

static CFG: OnceLock<Cfg> = OnceLock::new();

impl Cfg {
    pub fn from_props(p: &std::collections::HashMap<String, String>) -> Self {
        let get = |k: &str| p.get(k).map(|s| s.as_str());
        let base = get("karo-anticheat").and_then(Mode::parse).unwrap_or(Mode::Enforce);
        // BDS の server-authoritative-movement: client-auth なら動きは見ない。server-auth（strict でない）は
        // 「ずれたらクライアントの位置を受け入れる」ので戻さずに記録だけ。server-auth-with-rewind か strict=true なら戻す
        // （12/8 ロビー: BDS は server-auth で戻さなかったのに、karo は Enforce で頻繁に戻していた）
        let strict_mv = get("server-authoritative-movement-strict").is_some_and(|v| v.trim() == "true");
        let mv_base = match get("server-authoritative-movement").map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) if Mode::parse(&v) == Some(Mode::Off) => Mode::Off,
            Some(v) if v == "server-auth" && !strict_mv && base == Mode::Enforce => Mode::Observe,
            _ => base,
        };
        let m = |k: &str, d: Mode| get(k).and_then(Mode::parse).unwrap_or(d);
        let f = |k: &str, d: f32| get(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(d);
        let strict = get("server-authoritative-movement-strict").is_some_and(|v| v.trim() == "true");
        // BDS: attack-range-validation が書いてあればそれ（disabled/observe/enforce）
        let attack = match get("server-authoritative-entity-attack-range-validation").and_then(Mode::parse) {
            Some(x) if p.contains_key("karo-anticheat-attack") => m("karo-anticheat-attack", x),
            _ => m("karo-anticheat-attack", base),
        };
        Cfg {
            movement: m("karo-anticheat-movement", mv_base),
            flight: m("karo-anticheat-flight", mv_base),
            phase: m("karo-anticheat-phase", mv_base),
            // 動きの検査が見るだけ（server-auth）でも戻す（領土の保護。取り消した所を通ったときだけ）
            cancel_phase: m("karo-anticheat-cancel-phase", base),
            block: m("karo-anticheat-block", base),
            attack,
            killaura: m("karo-anticheat-killaura", if base == Mode::Off { Mode::Off } else { Mode::Observe }),
            inventory: m("karo-anticheat-inventory", base),
            packets: m("karo-anticheat-packets", base),
            xray: get("karo-anti-xray").map(|v| v.trim() != "false").unwrap_or(true),
            xray_extra: get("karo-anti-xray-blocks").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
            score_threshold: f("player-movement-score-threshold", if strict { 10.0 } else { 20.0 }).max(1.0),
            distance_threshold: f("player-movement-distance-threshold", 0.3),
            duration_ticks: (f("player-movement-duration-threshold-in-ms", 500.0) / 50.0).round() as u64,
            acceptance: f("player-position-acceptance-threshold", 0.5),
            strict,
            break_time: get("server-authoritative-block-breaking").map(|v| v.trim() != "false").unwrap_or(true),
            pick_range_scalar: f("server-authoritative-block-breaking-pick-range-scalar", 1.5).max(1.0),
            attack_tolerance: f("server-authoritative-entity-attack-range-tolerance", 0.5),
            direction_threshold: f("player-movement-action-direction-threshold", 0.85).min(1.0),
            report_count: f("karo-anticheat-report-count", 10.0).max(1.0) as u32,
            report_window: f("karo-anticheat-report-window", 60.0).max(1.0) as u64,
            cps: f("karo-anticheat-cps", 20.0).max(1.0) as u32,
            killaura_threshold: f("karo-anticheat-killaura-threshold", 12.0).max(1.0),
        }
    }
}

/// 起動時に 1 回（Shared を作ったあと）。設定・ブロックの分類・アンチ X-ray の表を作る。
pub fn init(shared: &Shared) {
    let c = Cfg::from_props(&shared.config.props);
    eprintln!(
        "チート対策: 動き {:?}・飛ぶ {:?}・壁抜け {:?}・ブロック {:?}（壊す時間 {}）・攻撃 {:?}・キルオーラ {:?}・持ち物 {:?}・パケット {:?}・X-ray {}",
        c.movement, c.flight, c.phase, c.block, c.break_time, c.attack, c.killaura, c.inventory, c.packets, c.xray
    );
    blockcls::init(&shared.blocks, shared);
    let placed = crate::world::xray::placed_ores(crate::game::bp::feature::all());
    crate::world::xray::init(&shared.blocks, shared.air, c.xray, &placed, &c.xray_extra, &|h| blockcls::get(h) & blockcls::OPAQUE_FULL != 0);
    packets::init(&shared.config.root, &shared.config.props);
    let _ = CFG.set(c);
}

pub fn cfg() -> &'static Cfg {
    CFG.get_or_init(|| Cfg::from_props(&Default::default()))
}

/// 1 人ぶんの状態（Session に持つ）
#[derive(Default)]
pub struct AcState {
    pub mv: movement::MoveState,
    pub cb: combat::CombatState,
    pub bk: blocks::BreakState,
    pub pk: packets::PacketState,
    /// 種類ごとの検知の時刻（tick）。窓の外は捨てる
    hits: Vec<(&'static str, u64)>,
    /// ログの行を出した数（この秒・その秒）。荒らしでログを埋めない
    lines: (u64, u32),
    /// 持ち物を最後に確かめた tick
    pub inv_checked: u64,
    /// 掘り始めたときに先に知らせた、奥の鉱石と、その tick（live::dig_start）
    pub shown: Vec<([i32; 3], u64)>,
}

/// 運営へ知らせる控え（今はログに出すだけ。take_reports で取り出せる）
#[derive(Clone, Debug)]
pub struct Report {
    pub name: String,
    pub xuid: String,
    pub kind: &'static str,
    pub count: u32,
    pub detail: String,
}

static REPORTS: Mutex<Vec<Report>> = Mutex::new(Vec::new());

/// たまった知らせを取り出す（運営へつなぐ口。今は使う所が無い）
pub fn take_reports() -> Vec<Report> {
    std::mem::take(&mut *REPORTS.lock().unwrap())
}

/// 検知した: 1 行のログ（誰・何・値）と、回数が多ければ運営への知らせ。
pub fn flag(s: &mut Session, kind: &'static str, detail: std::fmt::Arguments) {
    let c = cfg();
    let now = s.tick;
    let window = c.report_window * 20;
    let st = &mut s.ac;
    st.hits.retain(|h| now.saturating_sub(h.1) <= window);
    st.hits.push((kind, now));
    let n = st.hits.iter().filter(|h| h.0 == kind).count() as u32;
    let sec = now / 20;
    if st.lines.0 != sec {
        st.lines = (sec, 0);
    }
    st.lines.1 += 1;
    let name = &s.identity.display_name;
    if st.lines.1 <= 5 {
        eprintln!("不正: {name} {kind} {detail}（{}秒で{n}回目）", c.report_window);
    } else if st.lines.1 == 6 {
        eprintln!("不正: {name} この秒はほかにもあり（ログを省く）");
    }
    if n == c.report_count || (n > c.report_count && (n - c.report_count) % (c.report_count * 5) == 0) {
        let detail = detail.to_string();
        eprintln!("運営へ: {name}（{}）が {kind} を {} 秒で {n} 回。最後: {detail}", s.identity.xuid, c.report_window);
        let mut r = REPORTS.lock().unwrap();
        if r.len() < 1000 {
            r.push(Report { name: name.clone(), xuid: s.identity.xuid.clone(), kind, count: n, detail });
        }
    }
}

/// 試験・調べ用: この人が今までに検知された回数（窓の中）
pub fn hit_count(s: &Session) -> usize {
    s.ac.hits.len()
}

// ---- 小さな道具 ----

pub(crate) fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// 目から箱（min, max）のいちばん近い点まで
pub(crate) fn dist_to_aabb(eye: [f32; 3], min: [f32; 3], max: [f32; 3]) -> f32 {
    let c = [eye[0].clamp(min[0], max[0]), eye[1].clamp(min[1], max[1]), eye[2].clamp(min[2], max[2])];
    dist3(eye, c)
}

/// 向き（yaw・pitch、度）→ 向きの単位ベクトル（統合版: yaw 0 = +z、90 = -x）
pub(crate) fn look_dir(yaw: f32, pitch: f32) -> [f32; 3] {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

/// 半直線と箱が当たるか（当たれば入る距離）
pub(crate) fn ray_aabb(o: [f32; 3], d: [f32; 3], min: [f32; 3], max: [f32; 3]) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::MAX);
    for i in 0..3 {
        if d[i].abs() < 1e-6 {
            if o[i] < min[i] || o[i] > max[i] {
                return None;
            }
            continue;
        }
        let (a, b) = ((min[i] - o[i]) / d[i], (max[i] - o[i]) / d[i]);
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

/// from → to の線が、丸ごとのブロック（不透明な四角）の中を通るか。
/// 箱は shrink だけ内へ縮めて見る（角をかすめる・1 tick のずれは見ない）。skip のブロックは数えない。
pub(crate) fn line_blocked(shared: &Shared, from: [f32; 3], to: [f32; 3], shrink: f32, skip: &[[i32; 3]]) -> Option<[i32; 3]> {
    let w = shared.world()?;
    let len = dist3(from, to);
    if len < 0.01 || len > 64.0 {
        return None;
    }
    let steps = (len / 0.1).ceil() as i32;
    let mut last = [i32::MIN; 3];
    for i in 1..steps {
        let t = i as f32 / steps as f32;
        let p = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t];
        let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
        if skip.contains(&b) {
            continue;
        }
        let f = [p[0] - b[0] as f32, p[1] - b[1] as f32, p[2] - b[2] as f32];
        if f.iter().any(|&v| v < shrink || v > 1.0 - shrink) {
            continue;
        }
        if b == last {
            continue;
        }
        last = b;
        let rid = w.block_at(b, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        if blockcls::get(rid) & blockcls::OPAQUE_FULL != 0 {
            return Some(b);
        }
    }
    None
}
