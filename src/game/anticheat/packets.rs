//! パケットの数と大きさの上限（荒らしを切る）。
//! - 全体: 1 秒に karo-anticheat-packets-per-second（既定 600・ため 3000）個、karo-anticheat-bytes-per-second
//!   （既定 4 MB・ため 16 MB）。超えたら切る（kick）。1 つのまとめに 2000 個を超えたら切る。
//! - 種類ごと: BDS の packetlimitconfig.json と同じ形（KARO_ROOT にあれば読む。無ければ BDS の既定と同じ）。
//!   超えた分は捨てる（BDS と同じ）。

use super::{cfg, flag};
use crate::game::session::Session;
use std::sync::OnceLock;

/// 種類の組・1 秒に減る量・ためられる量
struct Group {
    ids: Vec<u32>,
    drain: f32,
    max: f32,
}

struct Limits {
    groups: Vec<Group>,
    pps: f32,
    burst: f32,
    bps: f32,
    bburst: f32,
}

static LIMITS: OnceLock<Limits> = OnceLock::new();

fn default_groups() -> Vec<Group> {
    // BDS 1.26.66 の packetlimitconfig.json と同じ
    vec![
        Group { ids: vec![193, 4], drain: 0.0013, max: 1.0 },
        Group { ids: vec![9, 97], drain: 10.0, max: 50.0 },
        Group { ids: vec![93], drain: 10.0, max: 50.0 },
        Group { ids: vec![154], drain: 20.0, max: 60.0 },
        Group { ids: vec![356], drain: 1.0, max: 5.0 },
        // コマンド（77）も文字と同じに
        Group { ids: vec![77], drain: 10.0, max: 50.0 },
    ]
}

fn read_json(root: &std::path::Path) -> Option<Vec<Group>> {
    let t = std::fs::read_to_string(root.join("packetlimitconfig.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    let mut out = vec![];
    for g in v.get("limitGroups")?.as_array()? {
        let ids = g.get("minecraftPacketIds")?.as_array()?.iter().filter_map(|x| x.as_u64()).map(|x| x as u32).collect();
        let p = g.get("algorithm")?.get("params")?;
        out.push(Group { ids, drain: p.get("drainRatePerSec")?.as_f64()? as f32, max: p.get("maxBucketSize")?.as_f64()? as f32 });
    }
    Some(out)
}

pub fn init(root: &std::path::Path, props: &std::collections::HashMap<String, String>) {
    let f = |k: &str, d: f32| props.get(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(d);
    let groups = read_json(root).unwrap_or_else(default_groups);
    let (pps, bps) = (f("karo-anticheat-packets-per-second", 600.0), f("karo-anticheat-bytes-per-second", 4.0e6));
    let _ = LIMITS.set(Limits { groups, pps, burst: pps * 5.0, bps, bburst: bps * 4.0 });
}

#[derive(Default)]
pub struct PacketState {
    at: Option<std::time::Instant>,
    /// たまっている量（全体の数・大きさ・種類の組ごと）
    count: f32,
    bytes: f32,
    groups: Vec<f32>,
    dropped: u32,
}

impl PacketState {
    fn refill(&mut self, l: &Limits) {
        let now = std::time::Instant::now();
        let dt = self.at.map(|a| now.duration_since(a).as_secs_f32()).unwrap_or(0.0);
        self.at = Some(now);
        self.count = (self.count - dt * l.pps).max(0.0);
        self.bytes = (self.bytes - dt * l.bps).max(0.0);
        if self.groups.len() != l.groups.len() {
            self.groups = vec![0.0; l.groups.len()];
        }
        for (g, b) in l.groups.iter().zip(self.groups.iter_mut()) {
            *b = (*b - dt * g.drain).max(0.0);
        }
    }
}

/// まとめ 1 つを受け取った（展開した数・大きさ）。切るなら理由を返す。
pub fn on_batch(s: &mut Session, packets: usize, bytes: usize) -> Option<&'static str> {
    let c = cfg();
    if !c.packets.on() {
        return None;
    }
    let l = LIMITS.get()?;
    s.ac.pk.refill(l);
    s.ac.pk.count += packets as f32;
    s.ac.pk.bytes += bytes as f32;
    let (n, b) = (s.ac.pk.count, s.ac.pk.bytes);
    let why = if packets > 2000 {
        Some("1 つのまとめにパケットが多すぎる")
    } else if n > l.burst {
        Some("パケットが多すぎる")
    } else if b > l.bburst {
        Some("送る量が多すぎる")
    } else {
        None
    };
    if let Some(w) = why {
        flag(s, "パケットの上限", format_args!("{w}（まとめ {packets} 個・{bytes} バイト・ため {n:.0} 個/{b:.0} バイト）"));
        if c.packets.enforce() {
            return Some(w);
        }
        s.ac.pk.count = 0.0;
        s.ac.pk.bytes = 0.0;
    }
    None
}

/// パケット 1 つ。種類の上限を超えたら false（捨てる）
pub fn allow(s: &mut Session, pid: u32) -> bool {
    let c = cfg();
    if !c.packets.on() {
        return true;
    }
    let Some(l) = LIMITS.get() else { return true };
    let Some(gi) = l.groups.iter().position(|g| g.ids.contains(&pid)) else { return true };
    if s.ac.pk.groups.len() != l.groups.len() {
        s.ac.pk.refill(l);
    }
    if s.ac.pk.groups[gi] + 1.0 > l.groups[gi].max {
        s.ac.pk.dropped += 1;
        let d = s.ac.pk.dropped;
        if d % 50 == 1 {
            flag(s, "パケットの上限", format_args!("種類 {pid} が多すぎる（捨てた {d}）"));
        }
        return !c.packets.enforce();
    }
    s.ac.pk.groups[gi] += 1.0;
    true
}
