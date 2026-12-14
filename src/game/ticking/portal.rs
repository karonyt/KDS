//! ネザーゲートからゾンビピグリンが湧く（BDS 1.26.70.3 で測った。ゾンビピグリントラップの元）。
//!
//! - 地上（オーバーワールド）のネザーゲートのブロックごとに、難しさ / 2000 の確率（イージー 1・ノーマル 2・ハード 3。ピースフルは湧かない）。
//! - 試すのは ランダム tick のときと、ゲートが開いた瞬間（開いた全部のブロックで 1 回ずつ）。
//!   BDS: 6 ブロックのゲートを randomtickspeed 0 で開いて閉じるのを繰り返すと、開いた tick にだけ湧く。
//!   21×21（441 ブロック）のゲートでは 60 回開いて 32 体（1 回 0.53 体。441 × 2/2000 = 0.44）。
//!   「黒曜石の枠を火で開き、粉雪で消す」を繰り返すトラップはこれで動く（12/14 まで KDS は全く湧かなかった）。
//! - 湧く場所: その列のいちばん下のゲートのブロックの、ゲートの面の +側（axis x なら z+1・axis z なら x+1）の真ん中、高さ +0.1。
//! - domobspawning が false なら湧かない。数の上限は無い（BDS: 16 体いても湧き続けた）。
use super::Tk;
use crate::game::blocks::state;

/// その位置のゲートのブロックで 1 回試す（ランダム tick）
pub fn random(tk: &mut Tk, p: [i32; 3]) {
    try_spawn(tk, p);
}

/// ゲートが開いた: 全部のブロックで 1 回ずつ試す
pub fn opened(tk: &mut Tk, blocks: &[[i32; 3]]) {
    for &p in blocks {
        try_spawn(tk, p);
    }
}

fn try_spawn(tk: &mut Tk, p: [i32; 3]) {
    if crate::game::dim::current() != crate::game::dim::OVERWORLD {
        return;
    }
    let d = tk.sh.body.difficulty();
    if d <= 0 || tk.rand(2000) >= d as u32 {
        return;
    }
    if !tk.sh.body.gamerules.bool("domobspawning") {
        return;
    }
    let portal = tk.get(p);
    let axis_x = state::get_s(&tk.sh.blocks, portal, "portal_axis") != Some("z");
    // その列のいちばん下のゲート
    let mut b = p;
    for _ in 0..24 {
        let q = [b[0], b[1] - 1, b[2]];
        if state::name(&tk.sh.blocks, tk.get(q)) != "minecraft:portal" {
            break;
        }
        b = q;
    }
    let (dx, dz) = if axis_x { (0, 1) } else { (1, 0) };
    let pos = [(b[0] + dx) as f32 + 0.5, b[1] as f32 + 0.1, (b[2] + dz) as f32 + 0.5];
    let Some(def) = crate::game::mobs::tables().find("zombie_pigman") else { return };
    if crate::script::kevents_dmg::spawn_before(def, pos, crate::game::dim::current(), "Natural") {
        return;
    }
    let yaw = tk.rand(360) as f32;
    tk.ents.mobs.spawn(tk.sh, def, pos, yaw, false);
    if std::env::var_os("KARO_TICK_TRACE").is_some() {
        eprintln!("ネザーゲートからゾンビピグリン: {pos:?}");
    }
}
