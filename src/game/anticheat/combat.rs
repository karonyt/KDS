//! 戦闘の検査: 自分を殴る・届かない攻撃（BDS の entity-attack-range と同じ考え方: 普通の届く距離 + 許し）・
//! 速すぎる連打（1 秒に karo-anticheat-cps 回まで。それより多い分は通さない）・
//! キルオーラ（点数制。1 回では罰しない）: 見ていない方向・腕を振らない・1 tick に複数体・短い間に多数・
//! 壁越し・人間離れした向きの変わり方（大きく振ってぴったり中心）。

use super::{cfg, dist_to_aabb, flag, line_blocked, look_dir, ray_aabb};
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub struct CombatState {
    /// 最近の攻撃（tick・相手）
    recent: VecDeque<(u64, u64)>,
    /// 腕を振った最後の tick と、振ることがあるクライアントか
    pub last_swing: u64,
    pub swings_seen: bool,
    /// 前の tick の向きと、その tick に回った角度
    prev_look: Option<(f32, f32)>,
    turn: f32,
    /// キルオーラの点（時間で減る）と最後に数えた tick
    score: f32,
    score_tick: u64,
    /// この tick まで攻撃を通さない（キルオーラの enforce）
    block_until: u64,
    /// 連打で落とした数（ログ用）
    dropped: u32,
}

/// PlayerAuthInput のたびに（向きの変わり方を覚える）
pub fn note_look(s: &mut Session) {
    let (y, p) = (s.yaw, s.pitch);
    let st = &mut s.ac.cb;
    if let Some((py, pp)) = st.prev_look {
        let mut dy = (y - py).abs() % 360.0;
        if dy > 180.0 {
            dy = 360.0 - dy;
        }
        st.turn = (dy * dy + (p - pp) * (p - pp)).sqrt();
    }
    st.prev_look = Some((y, p));
}

pub fn note_swing(s: &mut Session) {
    s.ac.cb.last_swing = s.tick;
    s.ac.cb.swings_seen = true;
}

/// 相手の箱（足の位置・半分の幅・高さ）と次元
/// 殴られる側の箱（下の角, 上の角, 次元）。行動パックのモブの custom_hit_test（当たりの箱。Earth のゲートは高さ 36 まで）も含める
pub(crate) fn target_box(sessions: &HashMap<ConnId, Session>, ents: &crate::game::entities::Entities, target: u64) -> Option<([f32; 3], [f32; 3], i32)> {
    if let Some(t) = sessions.values().find(|s| s.runtime_id == target) {
        let f = [t.position[0], t.position[1] - 1.62, t.position[2]];
        return Some(([f[0] - 0.3, f[1], f[2] - 0.3], [f[0] + 0.3, f[1] + 1.8, f[2] + 0.3], t.dim));
    }
    let m = ents.mobs.list.get(&target)?;
    let d = m.def();
    let p = m.pos;
    let (bw, bh) = m.size();
    let hw = bw / 2.0;
    let mut min = [p[0] - hw, p[1], p[2] - hw];
    let mut max = [p[0] + hw, p[1] + bh, p[2] + hw];
    for b in &d.hitboxes {
        // pivot は箱の中心（足もとから）。向きは見ずに、回しても入るように幅の大きい方で
        let r = b.w / 2.0 + b.pivot[0].abs().max(b.pivot[2].abs());
        min = [min[0].min(p[0] - r), min[1].min(p[1] + b.pivot[1] - b.h / 2.0), min[2].min(p[2] - r)];
        max = [max[0].max(p[0] + r), max[1].max(p[1] + b.pivot[1] + b.h / 2.0), max[2].max(p[2] + r)];
    }
    Some((min, max, m.dim))
}

/// 攻撃を通すか
pub fn check_attack(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &crate::game::entities::Entities, id: ConnId, target: u64) -> bool {
    let c = cfg();
    if !c.attack.on() && !c.killaura.on() {
        return true;
    }
    let tb = target_box(sessions, ents, target);
    let Some(s) = sessions.get_mut(&id) else { return true };
    let tick = s.tick;
    if target == s.runtime_id {
        flag(s, "自分を殴る", format_args!("rid {target}"));
        return !c.attack.enforce();
    }
    let Some((min, max, dim)) = tb else { return true };
    let eye = s.position;
    if c.attack.on() {
        if dim != s.dim {
            flag(s, "別の次元を殴る", format_args!("rid {target}"));
            return !c.attack.enforce();
        }
        // 届く距離: サバイバル 3・クリエイティブ 6 + 許し（BDS tolerance）+ ラグの分 1
        let base = if s.game_mode == 1 { 6.0 } else { 3.0 };
        let lim = base + c.attack_tolerance + 1.0;
        let d = dist_to_aabb(eye, min, max);
        if d > lim {
            flag(s, "届かない攻撃", format_args!("{d:.2} ブロック（上限 {lim:.1}）rid {target}"));
            return !c.attack.enforce();
        }
        // 連打: 1 秒（20 tick）に cps 回まで
        let st = &mut s.ac.cb;
        while st.recent.front().is_some_and(|r| tick.saturating_sub(r.0) >= 20) {
            st.recent.pop_front();
        }
        if st.recent.len() as u32 >= c.cps {
            st.dropped += 1;
            let n = st.dropped;
            if n % 20 == 1 {
                flag(s, "速すぎる連打", format_args!("1 秒に {} 回を超えた（落とした {n}）", c.cps));
            }
            return !c.attack.enforce();
        }
    }
    let st = &mut s.ac.cb;
    st.recent.push_back((tick, target));
    if !c.killaura.on() {
        return true;
    }
    // ---- キルオーラの点 ----
    // 時間で減る（1 秒に 0.5）
    st.score = (st.score - (tick.saturating_sub(st.score_tick)) as f32 * 0.025).max(0.0);
    st.score_tick = tick;
    let mut add = 0.0f32;
    let mut why: Vec<&str> = vec![];
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
    let to = [center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]];
    let len = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt().max(1e-3);
    let look = look_dir(s.yaw, s.pitch);
    let dot = (look[0] * to[0] + look[1] * to[1] + look[2] * to[2]) / len;
    // 見ている線が、少し広げた箱に当たらない・向きが離れている
    let pad = 0.5;
    let hit = ray_aabb(eye, look, [min[0] - pad, min[1] - pad, min[2] - pad], [max[0] + pad, max[1] + pad, max[2] + pad]).is_some();
    if dot < 0.0 {
        add += 3.0;
        why.push("後ろ");
    } else if !hit && dot < c.direction_threshold {
        add += 1.5;
        why.push("見ていない");
    }
    // 腕を振らない（振ることのあるクライアントだけ）
    if st.swings_seen && tick.saturating_sub(st.last_swing) > 10 {
        add += 1.0;
        why.push("振らない");
    }
    // 1 tick に別の相手・1 秒に 4 体以上
    let same_tick: std::collections::HashSet<u64> = st.recent.iter().filter(|r| r.0 == tick).map(|r| r.1).collect();
    if same_tick.len() >= 2 {
        add += 2.0;
        why.push("同じ tick に複数");
    }
    let distinct: std::collections::HashSet<u64> = st.recent.iter().map(|r| r.1).collect();
    if distinct.len() >= 4 {
        add += 1.0;
        why.push("1 秒に多数");
    }
    // 大きく振って、ぴったり中心（2 度以内）
    let err = dot.clamp(-1.0, 1.0).acos().to_degrees();
    if st.turn > 40.0 && err < 2.0 {
        add += 1.0;
        why.push("瞬時に中心へ");
    }
    let turn = st.turn;
    // 壁越し（中心と頭の両方が丸ごとのブロックの向こう）
    let head = [center[0], min[1] + (max[1] - min[1]) * 0.9, center[2]];
    let eye_b = [eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32];
    if add > 0.0 || st.score > 0.0 || tick % 4 == 0 {
        if line_blocked(shared, eye, center, 0.1, &[eye_b]).is_some() && line_blocked(shared, eye, head, 0.1, &[eye_b]).is_some() {
            add += 2.0;
            why.push("壁越し");
        }
    }
    let st = &mut s.ac.cb;
    st.score += add;
    if st.score >= c.killaura_threshold {
        let sc = st.score;
        st.score = c.killaura_threshold * 0.5;
        st.block_until = tick + 60;
        flag(s, "キルオーラの疑い", format_args!("点 {sc:.1}（最後: {} ・ずれ {err:.1} 度・回転 {turn:.0} 度・1 秒に {} 体）", why.join("・"), distinct.len()));
    }
    if c.killaura.enforce() && tick < s.ac.cb.block_until {
        return false;
    }
    true
}
