//! 乗り物（ボート・トロッコ）の丈夫さ。BDS 1.26.70.3 で殴って測った（12/10、tools/use-cmp/hit.py と素手・木の道具での追加の測り）。
//!
//! - 丈夫さ（メタデータ 1）は 40。人が殴ると ボートは 10 × 攻撃力、トロッコは 8 × 攻撃力 減る。0 以下で壊れてアイテムになる
//!   （木の剣 5 なら 1 回、素手 1 ならボート 4 回ぶん・トロッコ 5 回ぶん）。
//! - 毎 tick 1 ずつ戻る。ボートは 40 まで、トロッコは 20 まで（だから間をあけて素手で殴っても壊れない）。
//! - 揺れ（11）は殴ると 10 になり、毎 tick 1 減る。揺れの向き（12）は殴るたびに裏返る（初め 1）。
//! - 傷の出来事（2）・体力の知らせ・吹き飛びは送らない。武器はふつうに傷む。知らせは変わった項目だけ、殴った次の tick から。
//! - クリエイティブは 1 回で消える（何も落とさない。mod.rs の creative_break）。
//!
//! 爆発・矢・火など、殴る以外の傷は前のまま（体力で数える。BDS では測っていない）。

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// 丈夫さが減っている・揺れている乗り物があるか（無ければ毎 tick の見回りを飛ばす）
static ACTIVE: AtomicBool = AtomicBool::new(false);

const FULL: f32 = 40.0;

/// 人が殴った。壊れるなら体力を 0 にする（後始末は on_death）。
pub(super) fn hit(m: &mut Mob, dmg: f32) {
    let boat = m.def().vehicle == Some(defs::VehicleKind::Boat);
    let x = &mut m.ai.x;
    x.hull_lost += dmg * if boat { 10.0 } else { 8.0 };
    x.hull_shake = 10;
    x.hull_flip = !x.hull_flip;
    x.hull_new = true;
    if x.hull_lost >= FULL {
        m.health = 0.0;
    }
    ACTIVE.store(true, Ordering::Relaxed);
}

pub(super) fn tick(m: &mut Mobs, out: &mut Outbox) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    let mut any = false;
    for mb in m.list.values_mut() {
        if (mb.ai.x.hull_lost <= 0.0 && mb.ai.x.hull_shake == 0) || mb.dead.is_some() || mb.health <= 0.0 {
            continue;
        }
        let boat = mb.def().vehicle == Some(defs::VehicleKind::Boat);
        // 戻る下限（減った量で数える）: ボートは全部戻る・トロッコは半分まで
        let floor = if boat { 0.0 } else { FULL / 2.0 };
        let x = &mut mb.ai.x;
        let mut keys: Vec<(u32, i32)> = vec![];
        if x.hull_lost > floor {
            x.hull_lost = (x.hull_lost - 1.0).max(floor);
            keys.push((1, (FULL - x.hull_lost) as i32));
        } else if x.hull_new {
            keys.push((1, (FULL - x.hull_lost) as i32));
        }
        if x.hull_shake > 0 {
            x.hull_shake -= 1;
            keys.push((11, x.hull_shake as i32));
        }
        if x.hull_new {
            x.hull_new = false;
            keys.push((12, if x.hull_flip { -1 } else { 1 }));
        }
        any |= x.hull_lost > floor || x.hull_shake > 0;
        if !keys.is_empty() {
            let rid = mb.rid;
            let p = packet(39, |w| {
                w.varu64(rid).varu32(keys.len() as u32);
                for (k, v) in &keys {
                    w.varu32(*k).varu32(2).u8(2);
                    w.vari32(*v);
                }
                w.varu32(0).varu32(0);
                w.varu64(0);
            });
            send_to(out, &mb.viewers, &p);
        }
    }
    ACTIVE.store(any, Ordering::Relaxed);
}

/// 位置が体の底よりどれだけ高いか。BDS 1.26.70.3 で測った（12/10）: 床（上面 120）に置いたボートの位置は 120.375、
/// トロッコは 120.35。水に浮いたボートは水面のブロックの 1 つ上 ちょうど（120.0）。
/// 12/10 までは体の底をそのまま位置にしていて、陸のボート・トロッコが BDS より 0.375・0.35 低かった
/// （クライアントは位置からこの分を引いて描くので、地面にめり込んで見えていたはず。実機では未確認）。
pub fn base_offset(d: &defs::MobDef) -> f32 {
    match d.vehicle {
        Some(defs::VehicleKind::Boat) => 0.375,
        Some(defs::VehicleKind::Minecart) => 0.35,
        None => 0.0,
    }
}

/// 体の底が床にちょうど off だけめり込んでいたら持ち上げる（床の高さで出した・前の版で保存した乗り物）。
/// それより深く・浅く埋まった物は動かさない: ピストンや人が置いたブロックに入られたトロッコは、その中で止まったまま
/// （BDS 1.26.70.3 12/23・OpEa.js・OpEb.js。前はブロックの上まで 1 マスずつ持ち上げ、ガラスで固めたトロッコが外へ出ていた #1610）
pub(super) fn unbury(m: &mut Mob, t: &mut Terrain, sh: &Shared, off: f32) {
    let feet = m.pos[1] - off + 0.01;
    let b = [m.pos[0].floor() as i32, feet.floor() as i32, m.pos[2].floor() as i32];
    let l = [m.pos[0] - b[0] as f32, feet - b[1] as f32, m.pos[2] - b[2] as f32];
    let top = t.walk_boxes(sh, b).iter().filter(|bx| l[0] >= bx[0] && l[0] <= bx[3] && l[1] >= bx[1] && l[1] <= bx[4] && l[2] >= bx[2] && l[2] <= bx[5]).map(|bx| bx[4]).fold(f32::MIN, f32::max);
    // 出たばかりの物は、床の高さより少し上（+0.1 など）で出したときも持ち上げる
    let deep = b[1] as f32 + top - (feet - 0.01);
    if top > f32::MIN && deep < off + 0.02 && (deep > off - 0.02 || m.age <= 3) {
        m.pos[1] = b[1] as f32 + top + off;
    }
}

/// ボートが浮く高さ（位置の y）。体の底（位置 − 0.375）のマスから上へ続く水の、いちばん上の面。底が水の中でなければ None。
/// BDS 1.26.70.3: 水面のブロック（上面 120）に浮いたボートの位置は 120.0（12/10 hit.py）。
/// 12/13 までは、ほかのモブと同じ浮き方（位置 + 0.6 が水なら上へ）で、位置が 119.4 あたりで止まっていた
/// （クライアントは位置から 0.375 引いて描くので、水面から 1 ブロック近く沈んで見えた。12/13 Earth「ボートが沈む」）。
pub(super) fn water_top(t: &mut Terrain, sh: &Shared, pos: [f32; 3]) -> Option<f32> {
    let (x, z) = (pos[0].floor() as i32, pos[2].floor() as i32);
    let mut y = (pos[1] - 0.375).floor() as i32;
    if !t.is_water(sh, [x, y, z]) {
        return None;
    }
    // 深い所へ沈んだボートも水面まで上げる（上へ 64 マスまで）
    for _ in 0..64 {
        if !t.is_water(sh, [x, y + 1, z]) {
            break;
        }
        y += 1;
    }
    Some((y + 1) as f32)
}

/// 水に浮くボートの上下（top = water_top）。沈んでいれば深さに合わせて上へ、水面より上なら落ちる。水面のそばで止める。
pub(super) fn float(m: &mut Mob, top: f32) {
    let dy = top - m.pos[1];
    if dy > 0.0 {
        m.vel[1] = m.vel[1] * 0.5 + (dy * 0.3).min(0.1);
    } else {
        m.vel[1] = (m.vel[1] - 0.04) * 0.5;
    }
    // 水面に着いた: ぴったり置いて止める（毎 tick 揺れて位置を送り続けない）
    if dy.abs() < 0.03 && m.vel[1].abs() < 0.04 {
        m.pos[1] = top;
        m.vel[1] = 0.0;
    }
    // 水の上を滑る（横の抵抗。陸の 0.546 よりよく滑る。BDS とは比べていない）
    m.vel[0] *= 0.9;
    m.vel[2] *= 0.9;
}
