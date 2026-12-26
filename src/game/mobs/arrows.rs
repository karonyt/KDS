//! 矢とトライデント（飛ぶ・当たる・刺さる・拾う・戻る）と、弓・クロスボウ・トライデントを使う所。
//! 数値: 矢の傷は速さ×2（切り上げ）・会心は +0〜(傷/2+1)・力は 1 段 +25%（Java/統合版）。
//! パンチ 1 段 +0.25 のノックバック・フレイム 5 秒燃える（dragonfly の item/enchantment）。
//! クロスボウ: 引く 1.25 秒（高速装填 1 段 −0.25 秒）・矢は速さ 3.15 でいつも会心・拡散は ±10 度の 3 本・
//! 貫通はレベルの数だけ突き抜ける・耐久は矢 1・花火 3（dragonfly の item/crossbow.go）。
//! トライデント: 傷 8・串刺し 1 段 +2.5（水の中か雨の中の相手）・忠誠は持ち主へ戻る（Java の ThrownTrident）・
//! 召雷は雷雨のときに当てた相手へ雷。

use super::*;
use crate::game::enchant;
use crate::game::inventory::Inv;
use crate::game::items::Tables;
use crate::game::survival;

/// トライデントの性質
#[derive(Clone)]
pub struct Trident {
    /// 投げたトライデント（拾う・戻ると持ち物へ）
    pub item: Stack,
    pub loyalty: i32,
    pub channeling: bool,
    pub impaling: i32,
    /// 投げたときの場所（戻ったらそこへ）
    pub slot: u8,
}

/// 矢の付け足し
#[derive(Clone, Default)]
pub struct ArrowEx {
    pub punch: i32,
    pub flame: bool,
    /// 撃った武器（弓・クロスボウ・トライデント）の略奪のレベル。倒したときのドロップ数に効く
    pub looting: i32,
    /// 貫通（突き抜ける数）と、もう当たった相手
    pub pierce: i32,
    pub pierced: Vec<u64>,
    /// 拾える物（サバイバルで撃った矢）
    pub pickup: Option<Stack>,
    /// クリエイティブで撃った・投げた（クリエイティブの人が触れると消える。物は渡さない。サバイバルの人は拾えない）
    pub creative: bool,
    pub trident: Option<Trident>,
    /// モブ（ドラウンド）が投げたトライデント: 拾えず、時間（1200 tick）で消える
    pub mob_thrown: bool,
    /// 忠誠で戻っている途中
    pub returning: bool,
    /// 火の玉（1 = ガストの大きい火の玉: 当たると爆発 1・2 = ブレイズの小さい火の玉: 5 と火・3 = ドラゴンの火の玉: 当たった所にドラゴンの息の雲・
    /// 6 = ウィザーの頭蓋骨・7 = 青い頭蓋骨: 当たると 8 とウィザーの効果・爆発 1。wither.rs）。重力なし
    pub fireball: u8,
    /// ディスペンサーが撃った（撃った者なし。モブにも当たる）
    pub dispensed: bool,
    /// シュルカーの弾が追うプレイヤー（fireball 4）
    pub homing: Option<ConnId>,
    /// シュルカーの弾の進む向き（0〜5 = 下・上・北・南・西・東。None = まっすぐ相手へ）・目当ての速さ・向きを選び直すまでの tick（shulker_steer）
    pub shk_dir: Option<u8>,
    pub shk_delta: [f32; 3],
    pub shk_steps: i32,
    /// 最後に送った向き（pitch, yaw 度）。刺さって止まった後もこの向きのまま
    pub rot: Option<[f32; 2]>,
    /// 効能付きの矢（矢のアイテムの aux = ポーションの番号 + 1。0 = ふつうの矢）。当たると効果（tipped_effects）
    pub tip: u32,
    /// 持ち主の変わらない鍵（保存の OwnerID・OwnerNew。tame::owner_key: BDS から来た人は BDS の UniqueID、ほかは XUID か名前から）。
    /// 0 = プレイヤーでない。shooter の ConnId は入り直す・再起動で変わるので、忠誠で戻る先・元のスロットはこれで探し直す
    pub owner_key: i64,
    /// ピストンの頭に押されて刺さったままの間（tick）。この間は近くのブロックが変わっても外れない（押した頭が出てくるため）
    pub pushed: u8,
    /// 一度でもピストンに押されたトライデント。止まっていても、触れたモブに傷を与える（12/16 運営「トライデントは止まっている」）
    pub was_pushed: bool,
    /// トラップドアが開け閉めされた直後の残り（tick）。この間は傷の当たりを広げる
    pub trap: u8,
    /// トライデントがモブ・人に当たったあと、ブロックに触れる（刺さる・着地する）までは次の相手に当たらない
    /// （wiki: In Bedrock Edition, a trident can damage multiple entities as long as it touches a solid block before damaging the next entity）
    pub spent: bool,
    /// トライデントがプレイヤーに最初に投げられてからの tick（None = 分からない＝読み込んだ物など。古い物として扱う）。
    /// 跳ね返されても・刺さっても数え直さない（12/16 運営「発射開始時刻は、プレイヤーによって最初に発射された時刻」）
    pub flight: Option<u32>,
    /// ピストンで外れて落ちている間は向きを変えない（速さから向きを出すと真下を向いて縦になっていた。12/16 運営）
    pub lock_rot: bool,
    /// 支えが無くなって落ちているトライデント: 向きは落ちる向きへ 1 tick に 2 割ずつ（turn_step）
    pub tumble: bool,
    /// トライデントが刺さっているブロックのマス（保存の StuckToBlockPos）。このマスの当たりから先（pos）が離れたら、ほかのブロックに触れていても落ちる
    /// （off_stuck_block）。None = 分からない・ピストンで動かされた物（前と同じ、体の箱の見方 stuck_still だけ）
    pub stuck_to: Option<[i32; 3]>,
    /// 記録から読んだばかりで、stuck_to がまだ本当か分からない（12/22 より前の KDS は、向きから出したおよその位置を書いていた。
    /// 触れていなければ None に戻す。間違った位置で、刺さっている物を落とさない）
    pub stuck_check: bool,
    /// トライデントが外れたときの、信号の tick の数（redstone::steps）。落ち始めるまで、信号の tick も同じだけ進むのを待つ（tick_arrows の「遅れの取り戻し」）
    pub loose_at: Option<u32>,
    /// 外れたブロックのマス（落ち始めるのを待つ間だけ使う。この間に保存したら、まだ刺さっている物として書く）
    pub loose_from: Option<[i32; 3]>,
    /// 記録から読んだときの信号の tick の数。SETTLE 進むまでは外さない（読み込んだ直後は、止まっていたクロックが動き直すまでに間がある）
    pub settle: Option<u32>,
}

/// 記録から読んだトライデントを外さずに待つ信号の tick。2 tick だけ開くトラップドア（オブザーバーのクロック）が開いた瞬間に保存すると、
/// 起こしたあと閉じるまでに 2 tick より長くかかり、装置から抜けていた（BDS 1.26.70.3 では残る。12/22）。支えが本当に無ければ 1 秒後に落ちる
const SETTLE: u32 = 20;

/// 撃った矢（モブの飛び道具・プレイヤーの弓/クロスボウ・トライデント）。
pub struct Arrow {
    pub rid: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub owner: u64,
    pub owner_name: String,
    pub age: u32,
    pub stuck: bool,
    pub(super) viewers: HashSet<ConnId>,
    /// プレイヤーが撃った（その人・会心・力のエンチャント）
    pub shooter: Option<(ConnId, bool, i32)>,
    pub ex: ArrowEx,
    /// 次元
    pub dim: i32,
}

/// 矢・火の玉・トライデントのエンティティの種類
pub(crate) fn arrow_type(a: &Arrow) -> &'static str {
    match a.ex.fireball {
        1 => "minecraft:fireball",
        2 => "minecraft:small_fireball",
        3 => "minecraft:dragon_fireball",
        4 => "minecraft:shulker_bullet",
        5 => "minecraft:llama_spit",
        6 => "minecraft:wither_skull",
        7 => "minecraft:wither_skull_dangerous",
        _ if a.ex.trident.is_some() => "minecraft:thrown_trident",
        _ => "minecraft:arrow",
    }
}

/// 飛ぶ向きから矢の向き（pitch, yaw 度）。止まっているときは最後の向き。
/// BDS 1.26.66 の矢・投げ物の決まり（ディスペンサーの矢で撮った）: 上向きの pitch が +（= atan2(vy, h)）、yaw = atan2(vx, vz)。
/// プレイヤーの向きとは pitch・yaw とも符号が逆（+x へ少し下向きに飛ぶ矢は pitch 358.6・yaw 90）
pub(crate) fn arrow_rot(a: &Arrow) -> [f32; 2] {
    if a.ex.lock_rot || a.ex.tumble {
        if let Some(r) = a.ex.rot {
            return r;
        }
    }
    let v = a.vel;
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    if h * h + v[1] * v[1] < 1e-8 {
        return a.ex.rot.unwrap_or([0.0, 0.0]);
    }
    [v[1].atan2(h).to_degrees(), v[0].atan2(v[2]).to_degrees()]
}

/// 外れて落ちるトライデントの向きを 1 tick 進める。BDS 1.26.70.3（12/22、ガラスに刺して壊した）: pitch −2.4 → −1.9 → −19.5 → −33.6 →
/// −44.9 → −53.9、yaw −179.6 → −143.7 → −114.9 → −92 → … ＝ 速さの向き（止まっている間は 0・0、落ちている間は −90・0）へ 0.2 ずつ。
/// 着いたらその斜めのまま。前は落ちた瞬間に真下を向き、床に垂直に刺さって見えた（12/22 #1545）
fn turn_step(rot: [f32; 2], vel: [f32; 3]) -> [f32; 2] {
    let h = (vel[0] * vel[0] + vel[2] * vel[2]).sqrt();
    let to = [vel[1].atan2(h).to_degrees(), vel[0].atan2(vel[2]).to_degrees()];
    [0, 1].map(|i| rot[i] + (to[i] - rot[i]) * 0.2)
}

/// 小さい火の玉・燃える矢が当たった消えた焚き火に火がつく（BDS 1.26.70.3 12/22・bp/Tickdp: ディスペンサーのファイヤーチャージで点いた。
/// 矢は minecraft.wiki「Campfire」の Usage・燃える矢の測定はしていない）
fn light_campfire(shared: &Shared, dim: i32, p: [i32; 3]) {
    use crate::game::blocks::state;
    let _dim = crate::game::dim::enter(dim);
    let Some(w) = shared.world() else { return };
    let Some(r) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { return };
    if matches!(state::short(&shared.blocks, r), "campfire" | "soul_campfire") {
        let lit = state::set(&shared.blocks, r, &[("extinguished", state::V::B(false))]);
        if lit != r {
            w.set_block(p, lit, &shared.blocks, shared.air, shared.fallback_block);
        }
    }
}

/// 位置と向きを送る（向きを覚える）。向きを送らないと矢・トライデントがいつも北・水平を向いていた（12/7 実機）
fn arrow_move(a: &mut Arrow, flags: u8) -> Vec<u8> {
    let r = arrow_rot(a);
    a.ex.rot = Some(r);
    let b = |d: f32| ((d.rem_euclid(360.0)) / 360.0 * 256.0) as u8;
    crate::proto::packets::packet(18, |w| {
        // 頭の向きは 0（BDS と同じ）
        w.varu64(a.rid).u8(flags).vec3(a.pos).u8(b(r[0])).u8(b(r[1])).u8(0);
    })
}

/// 体の箱の幅の半分と高さ（data/vanilla の collision_box: 矢 0.25×0.25・トライデント 0.25×0.35）
/// トライデントの当たりの余白（相手の箱の外へ広げる分）。12/16 運営:
/// 投げてから 2 tick（0.1 秒）以内は 0、6 tick（0.3 秒）経ったら 0.3。間（3〜5 tick）は直線で増やす（運営の指定なし・Claude の判断）。
/// 時刻はプレイヤーが最初に投げた時から（ArrowEx.flight）。分からない物は 0.3
pub(crate) fn trident_margin(a: &Arrow) -> f32 {
    match a.ex.flight {
        None => 0.3,
        Some(t) if t <= 2 => 0.0,
        Some(t) if t >= 6 => 0.3,
        Some(t) => 0.3 * (t - 2) as f32 / 4.0,
    }
}

/// 飛び道具が当たるモブの箱（ワールドの座標 [x0, y0, z0, x1, y1, z1]）。ふつうは足元から幅 × 高さ（metadata の大きさ）。
/// シュルカーだけは、くっついたマスと開いた分（shulker::proj_box。BDS 1.26.70.3 は 0.6 × 1.8 ではなくこの箱で当てる）
pub(crate) fn mob_box(mb: &super::Mob) -> [f32; 6] {
    if mb.def().id == super::shulker::ID {
        return super::shulker::proj_box(mb);
    }
    let (w, h) = mb.size();
    // ボート・トロッコの位置は体の底より 0.375・0.35 高い。前は位置をそのまま底にしていて、石に埋まったトロッコ（上の面は石の 0.3 下）が
    // 石の上に出ていることになり、上に落ちた・ピストンで押されたトライデントで壊れた（12/23 #1560）
    let y = mb.pos[1] - mb.base_off();
    [mb.pos[0] - w / 2.0, y, mb.pos[2] - w / 2.0, mb.pos[0] + w / 2.0, y + h, mb.pos[2] + w / 2.0]
}

pub(crate) fn body_box(a: &Arrow) -> (f32, f32) {
    (0.125, if a.ex.trident.is_some() { 0.35 } else { 0.25 })
}

/// この tick の道すじ（pos → next）で最初に入るブロックの箱（道すじの割合・マス・入る点）
fn sweep_hit(terrain: &mut super::physics::Terrain, shared: &Shared, pos: [f32; 3], vel: [f32; 3], next: [f32; 3]) -> Option<(f32, [i32; 3], [f32; 3])> {
    let lo = [0, 1, 2].map(|i| pos[i].min(next[i]).floor() as i32);
    let hi = [0, 1, 2].map(|i| pos[i].max(next[i]).floor() as i32);
    let mut best: Option<(f32, [i32; 3], [f32; 3])> = None;
    if (0..3).all(|i| hi[i] - lo[i] <= 8) {
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let cb = [x, y, z];
                    // 柵・板ガラス・鉄格子は隣とつながる腕も（BDS 1.26.70.3: 並べた板ガラスの下の面に、柱から外れた z 5.59 で刺さる）
                    for bx in terrain.clip(shared, cb).iter() {
                        // 道すじと箱の交わり（入る時刻 ≦ 出る時刻。thrown::entry は入る側しか見ないので、ここで両方見る）
                        let (mut k_in, mut k_out) = (0.0f32, 1.0f32);
                        let mut miss = false;
                        for i in 0..3 {
                            let (lo, hi) = (cb[i] as f32 + bx[i], cb[i] as f32 + bx[i + 3]);
                            if vel[i].abs() < 1e-6 {
                                if pos[i] < lo || pos[i] > hi {
                                    miss = true;
                                }
                            } else {
                                let (k1, k2) = ((lo - pos[i]) / vel[i], (hi - pos[i]) / vel[i]);
                                k_in = k_in.max(k1.min(k2));
                                k_out = k_out.min(k1.max(k2));
                            }
                        }
                        // 閉じたゲートは、マスより上から入る矢を止めない（thrown::over）
                        if super::thrown::over(bx, cb, pos, vel) {
                            continue;
                        }
                        if !miss && k_in <= k_out && best.is_none_or(|bb| k_in < bb.0) {
                            best = Some((k_in, cb, [0, 1, 2].map(|i| pos[i] + vel[i] * k_in)));
                        }
                    }
                }
            }
        }
    }
    best
}

/// 刺さったままでいられるか: 体の箱を 0.06 広げた所にブロックの当たりがある（Java の AbstractArrow.shouldFall と同じ考え）。
/// 読めないチャンク（まだ読み込んでいない所）では外さない
fn stuck_still(a: &Arrow, terrain: &mut super::physics::Terrain, shared: &Shared) -> bool {
    stuck_still_n(a, terrain, shared, true)
}

fn stuck_still_n(a: &Arrow, terrain: &mut super::physics::Terrain, shared: &Shared, again: bool) -> bool {
    let (hw, h) = body_box(a);
    let e = 0.06;
    let lo = [a.pos[0] - hw - e, a.pos[1] - e, a.pos[2] - hw - e];
    let hi = [a.pos[0] + hw + e, a.pos[1] + h + e, a.pos[2] + hw + e];
    for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
    for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
        let b = [x, y, z];
        // 柵・板ガラス・鉄格子の腕にも刺さる（sweep_hit と同じ箱で見る。前は腕に刺さった矢が次の tick に外れ、また刺さるのを繰り返して宙に止まって見えた）
        for bx in terrain.clip(shared, b).iter() {
            let (bl, bh) = ([x as f32 + bx[0], y as f32 + bx[1], z as f32 + bx[2]], [x as f32 + bx[3], y as f32 + bx[4], z as f32 + bx[5]]);
            if (0..3).all(|i| lo[i] < bh[i] && hi[i] > bl[i]) {
                // 覚え（Terrain）が古くないか、10 tick ごとにワールドで確かめる（壊された支えを覚えが持ったままだと、刺さった物が宙に残る）
                if again && a.age % 10 == 0 && shared.world().and_then(|w| w.block_at(b, &shared.blocks, shared.air, shared.fallback_block)).is_some_and(|r| r != terrain.block(shared, b)) {
                    terrain.clear();
                    return stuck_still_n(a, terrain, shared, false);
                }
                return true;
            }
        }
    }
}
    }
    // 何も無い: チャンクが読めていなければ外さない
    shared.world().is_some_and(|w| w.block_at([a.pos[0].floor() as i32, a.pos[1].floor() as i32, a.pos[2].floor() as i32], &shared.blocks, shared.air, shared.fallback_block).is_none())
}

/// トライデントが刺さっているブロック（stuck_to）の当たりから、先（pos）が離れたか。
/// BDS 1.26.70.3（12/22 #1610 で測った）: 刺さった物は刺さったブロックだけを見ていて、後ろの壁や、閉じて上に来た板に体が触れていても落ちる。
/// - 開いた上付きのトラップドア（板の面 z 0.183）に刺したトライデントは、閉じると落ちる（真後ろに壁があってもなくても）
/// - 閉じた板の上の z 0.196・0.211 のトライデントは、開くと（板は z 0〜0.1825）落ちる。z 0.183・0.152 は開いた板に触れているので、開け閉めしても動かない
///   （12/14 の「閉じたトラップドアの上に落ちたトライデントは開け閉めしても動かない」は、この触れている場合）
/// 余裕 0.01 は、遠い座標の f32 の丸めの分（BDS は 0.0135 離れていれば落ちる）
fn off_stuck_block(a: &mut Arrow, terrain: &mut super::physics::Terrain, shared: &Shared) -> bool {
    let Some(b) = a.ex.stuck_to.filter(|_| a.ex.trident.is_some()) else { return false };
    if touches(a.pos, b, terrain, shared) {
        a.ex.stuck_check = false;
        return false;
    }
    // 覚え（Terrain）が古いだけでないか・チャンクが読めているかを、ワールドで確かめてから外す
    let off = match shared.world().and_then(|w| w.block_at(b, &shared.blocks, shared.air, shared.fallback_block)) {
        None => return false,
        Some(r) if r == terrain.block(shared, b) => true,
        Some(_) => {
            terrain.clear();
            !touches(a.pos, b, terrain, shared)
        }
    };
    if std::mem::take(&mut a.ex.stuck_check) && off {
        a.ex.stuck_to = None;
        return false;
    }
    off
}

/// 点 p がマス b の当たり（柵などの腕も）に触れているか（余裕 0.01）
fn touches(p: [f32; 3], b: [i32; 3], terrain: &mut super::physics::Terrain, shared: &Shared) -> bool {
    let hit = |bx: &[f32; 6]| (0..3).all(|i| p[i] >= b[i] as f32 + bx[i] - 0.01 && p[i] <= b[i] as f32 + bx[i + 3] + 0.01);
    terrain.clip(shared, b).iter().any(hit)
}

/// ピストンで動かした（redstone::shove）: 見ている人へ位置を送る。keep = 刺さったままにする（横から頭に押された）。
/// そうでなければ外して、速さ 0 から落とす
pub(crate) fn pushed(a: &mut Arrow, out: &mut Outbox, keep: bool) {
    // 押された直後の 4 tick は、触れたモブに傷を与える（トライデント。tick の頭の「ピストンで押されたトライデント」）
    a.ex.pushed = 4;
    a.ex.was_pushed = true;
    a.ex.stuck_to = None;
    a.ex.tumble = false;
    a.ex.loose_at = None;
    if a.ex.trident.is_some() {
        // 処理場で毎分 2,800 行になるので、調べるとき（KARO_DEBUG）だけ出す
        if std::env::var_os("KARO_DEBUG").is_some() {
            crate::console::log(crate::console::Level::Info, &format!("[トライデント] 押された rid={} 座標=({:.2},{:.2},{:.2}) 刺さり={} dim={}", a.rid, a.pos[0], a.pos[1], a.pos[2], a.stuck, a.dim));
        }
    }
    if !(a.stuck && keep) {
        a.stuck = false;
        a.vel = [0.0; 3];
        a.ex.lock_rot = a.ex.rot.is_some();
    }
    let mv = arrow_move(a, 0);
    send_to(out, &a.viewers, &mv);
}

/// 刺さった物のすぐそば（体の箱を 0.06 広げた所）のブロックが、この tick に変わったか（Terrain::edited）。
/// BDS 1.26.70.3: 床に刺さったトライデントの横でピストンの頭が縮むと、その場で刺さり直す（item.trident.hit_ground）
fn edited_near(a: &Arrow, terrain: &mut super::physics::Terrain, shared: &Shared) -> bool {
    let ed = terrain.edited();
    if ed.is_empty() {
        return false;
    }
    let (hw, h) = body_box(a);
    let e = 0.06;
    let lo = [(a.pos[0] - hw - e).floor() as i32, (a.pos[1] - e).floor() as i32, (a.pos[2] - hw - e).floor() as i32];
    let hi = [(a.pos[0] + hw + e).floor() as i32, (a.pos[1] + h + e).floor() as i32, (a.pos[2] + hw + e).floor() as i32];
    // トラップドアの開け閉めでは、まだ触れていれば刺さったまま（BDS 1.26.70.3: 閉じたトラップドアの上に落ちたトライデントは、
    // そのあと開け閉めしても動かない。触れなくなったときだけ stuck_still で落ちる）
    let ed: Vec<[i32; 3]> = ed.iter().copied().filter(|p| (0..3).all(|i| p[i] >= lo[i] && p[i] <= hi[i])).collect();
    ed.into_iter().any(|p| !crate::game::blocks::state::short(&shared.blocks, terrain.block(shared, p)).ends_with("trapdoor"))
}

/// 触れているトラップドアが、この tick に開け閉めされたか（トライデントの傷の判定用）。
/// BDS ではトラップドアの開け閉めでトライデントは動かないが、運営の希望で、ガチャガチャしたときも「押された」扱いで
/// 触れた敵に傷を与える（12/16 運営「トラップドアでガチャガチャやったときもダメージ入るように」）
fn trapdoor_toggled_near(a: &Arrow, terrain: &mut super::physics::Terrain, shared: &Shared) -> bool {
    let ed = terrain.edited();
    if ed.is_empty() {
        return false;
    }
    let (hw, h) = body_box(a);
    let e = 0.06;
    let lo = [(a.pos[0] - hw - e).floor() as i32, (a.pos[1] - e).floor() as i32, (a.pos[2] - hw - e).floor() as i32];
    let hi = [(a.pos[0] + hw + e).floor() as i32, (a.pos[1] + h + e).floor() as i32, (a.pos[2] + hw + e).floor() as i32];
    let ed: Vec<[i32; 3]> = ed.iter().copied().filter(|p| (0..3).all(|i| p[i] >= lo[i] && p[i] <= hi[i])).collect();
    ed.into_iter().any(|p| crate::game::blocks::state::short(&shared.blocks, terrain.block(shared, p)).ends_with("trapdoor"))
}

/// Java の人に見せる種類（src/java/shot.rs から）。Java に wither_skull_dangerous は無い（wither_skull の dangerous）ので wither_skull に
pub(crate) fn java_type(a: &Arrow) -> &'static str {
    match arrow_type(a) {
        "minecraft:wither_skull_dangerous" => "minecraft:wither_skull",
        t => t,
    }
}

/// 見た目の印（metadata の 0）。BDS 1.26.70.3 の bp/KaroAim1 ほか（矢 364 本・トライデント 63・火の玉 18・唾 3・シュルカーの弾 23）:
/// - 5 見えない: 出た tick だけ。次の tick から 14・34（動いている）が付いて見える。前は撃った人の目の前に、出た瞬間から見えていた
/// - 34 は止まると消える
/// - 48 当たり・49 重力: 重力の無い火の玉にも付く。シュルカーの弾だけ 48 が無い（行動パックの minecraft:physics と同じ）
/// - 13 会心: 後ろに粒が出る（クライアントが描く）。人が撃った、クロスボウの矢と、弓を引ききった矢。出た tick から付き、当たると消える
///   （BDS 1.26.70.3 12/25 bp/KaroMsP1: 弓は 20 tick から・19 tick では付かない）
/// - 52 エンチャントの光: 忠誠・串刺し・チャネリングのどれでも、投げたトライデントに付く
fn arrow_flags(a: &Arrow) -> i64 {
    let burning = a.ex.flame || matches!(a.ex.fireball, 1..=3);
    let glint = a.ex.trident.as_ref().is_some_and(|t| !crate::game::survival::enchantments(&t.item).is_empty());
    let mut f = burning as i64 | (1 << 49) | ((glint as i64) << 52);
    if a.ex.fireball != 4 {
        f |= 1 << 48;
    }
    if a.stuck {
        return f | (1 << 14);
    }
    let crit = a.ex.fireball == 0 && a.ex.trident.is_none() && a.shooter.is_some_and(|s| s.1);
    f |= (crit as i64) << 13;
    if a.age == 0 {
        return f | (1 << 5);
    }
    f | (1 << 14) | (1 << 34)
}

/// 見た目の印だけを送り直す（SetActorData）
fn arrow_flags_packet(a: &Arrow) -> Vec<u8> {
    packet(39, |w| {
        w.varu64(a.rid).varu32(1).varu32(0).varu32(7).u8(7).vari64(arrow_flags(a));
        w.varu32(0).varu32(0);
        w.varu64(0);
    })
}

/// 刺さって止まった: 会心は終わり（Java の AbstractArrow も、刺さると会心を消す）
fn arrow_still(a: &mut Arrow, out: &mut Outbox) {
    if let Some(s) = a.shooter.as_mut() {
        s.1 = false;
    }
    send_to(out, &a.viewers, &arrow_flags_packet(a));
}

pub(super) fn arrow_add(a: &Arrow) -> Vec<u8> {
    let ty = arrow_type(a);
    packet(13, |w| {
        w.vari64(a.rid as i64).varu64(a.rid).string(ty);
        let r = arrow_rot(a);
        w.vec3(a.pos).vec3(a.vel).f32(r[0]).f32(r[1]).f32(0.0).f32(0.0);
        w.varu32(0);
        let ty = |w: &mut Writer, key: u32, t: u32| {
            w.varu32(key).varu32(t).u8(t as u8);
        };
        // 青いウィザーの頭蓋骨: 16（DisplayBlockState の番号 = WitherSkullDangerous）を 1。大きさ 0.15（BDS で撮った値）
        let blue = a.ex.fireball == 7;
        let size = if a.ex.fireball >= 6 { 0.15 } else { 0.25 };
        // 矢は 18（CustomDisplay、byte）に効能の aux（BDS 1.26.66 で撮った: aux 26 の矢は 18 = 26。ふつうの矢は 0）
        let plain_arrow = a.ex.fireball == 0 && a.ex.trident.is_none();
        w.varu32(4 + blue as u32 + plain_arrow as u32);
        if plain_arrow {
            ty(w, 18, 0);
            w.u8(a.ex.tip as u8);
        }
        ty(w, 0, 7);
        w.vari64(arrow_flags(a));
        ty(w, 5, 7);
        w.vari64(a.owner as i64); // 撃った者
        if blue {
            ty(w, 16, 0);
            w.u8(1);
        }
        ty(w, 53, 3);
        w.f32(size);
        ty(w, 54, 3);
        w.f32(size);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// 効能付きの矢の効果（BDS の arrow の on_hit arrow_effect）。tip は矢の aux（ポーションの番号 + 1）。
/// 時間はポーションの 1/8（即時のものは 1 回）。
pub fn tipped_effects(tip: u32) -> Vec<(i32, i32, i32)> {
    if tip <= 1 {
        return vec![];
    }
    crate::game::effects::potion_effects(tip - 1).into_iter().map(|(id, amp, t)| (id, amp, if crate::game::effects::is_instant(id) { 1 } else { (t / 8).max(1) })).collect()
}

/// モブが撃つ矢の aux（BDS の minecraft:shooter の aux_val: ストレイ 19 鈍化・ボグド 26 毒・パーチド 35 弱体化）
pub fn mob_tip(id: &str) -> u32 {
    match id {
        "minecraft:stray" => 19,
        "minecraft:bogged" => 26,
        "minecraft:parched" => 35,
        _ => 0,
    }
}

/// 串刺し（水生特攻）が効く相手か。統合版は「水か雨の中の相手すべて」（12/16 まで水のモブの種類と、どこかの雨だけを見ていて、
/// 水流のピグトラで水に入ったゾンビピグリンに効かず、水生特攻 V（8 + 12.5）の 1 発で倒れなかった。BDS は 1 発）。
/// 水のモブでも、陸にいれば効かない（BDS 1.26.70.3 12/22: 陸のドラウンドに水生特攻 V を投げて 7.872 ＝ 8 に防御 2。前は 20.5）。
/// 雨は地上の次元だけ（頭の上が空いているかは見ていない）
fn impaling_wet(mb: &super::Mob, terrain: &mut super::physics::Terrain, shared: &Shared, raining: bool) -> bool {
    let d = mb.def();
    (raining && mb.dim == 0) || super::physics::in_water(terrain, shared, mb.pos, mb.size().1)
}

struct Contact {
    arrow: u64,
    mob: u64,
    owner: Option<ConnId>,
    looting: i32,
    impaling: i32,
    pos: [f32; 3],
    src: serde_json::Value,
    proj: serde_json::Value,
    viewers: HashSet<ConnId>,
}

enum Hit2 {
    Player(ConnId),
    Mob(u64),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn tick_arrows(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, difficulty: i32, rng: &mut Rng) {
    if m.arrows.is_empty() {
        return;
    }
    let mut gone = vec![];
    // ピストンで押されたトライデントが触れたモブ（ループのあとで傷を入れる）
    let mut contacts: Vec<Contact> = vec![];
    // 召雷のトライデントが当たった所（位置・次元・投げた人）
    let mut strikes: Vec<([f32; 3], i32, ConnId)> = vec![];
    // モブの矢・火の玉が当たったモブ（撃った者, 当たった者）。あとで仕返しさせる（mobfight.rs）
    let mut struck: Vec<(u64, u64)> = vec![];
    // 火の矢が当たった TNT（位置, 次元）
    let mut ignite: Vec<([i32; 3], i32)> = vec![];
    // トライデントが当たった鍾乳石・つらら（位置, 次元）
    let mut spikes: Vec<([i32; 3], i32)> = vec![];
    // 火の玉の爆発（場所・撃ったモブ）
    let mut blasts: Vec<([f32; 3], u64, i32)> = vec![];
    // ドラゴンの火の玉が当たった所（場所・撃ったモブ・次元）
    let mut breaths: Vec<([f32; 3], u64, i32)> = vec![];
    // ウィザーの頭蓋骨が当たった所（場所・撃ったウィザー・次元・青）
    let mut skulls: Vec<([f32; 3], u64, i32, bool)> = vec![];
    let thunder = shared.ws.weather.lock().map(|w| w.thunder).unwrap_or(false);
    let raining = shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false);
    // 矢・トライデント・火の玉の当たりの間は、モブを ents へ戻しておく（mobs::lend と同じ）。モブの tick の間 ents.mobs は空の仮置きで、
    // 当たった傷の beforeEvents.entityHurt・projectileHit（before）から、当たったモブ・飛んできた物（damagingProjectile）が見えず、
    // アドオンの getComponent が InvalidEntityError・projectile の owner が読めず、傷が取り消されていた（12/16〜17 本番。近接は lend で直してあった）。
    // スクリプトが同期で動くのは before（読むだけ。書く関数は 99-hooks.js が例外にする）だけで、after は積んで後で流す
    let lent = crate::script::active();
    if lent {
        std::mem::swap(m, &mut ents.mobs);
    }
    // SAFETY: lent のとき本物は ents.mobs にある。ループの中で ents から触るのは落ちている物（spawn_item・ents.items）だけで、mobs には触れない。
    // スクリプト（with_w）が ents.mobs を読むのは、近接の lend と同じ形
    let mm: &mut Mobs = if lent { unsafe { &mut *(&mut ents.mobs as *mut Mobs) } } else { unsafe { &mut *(m as *mut Mobs) } };
    let Mobs { arrows, terrain, terrain_x, list, .. } = mm;
    for a in arrows.values_mut() {
        // 前の矢が当たっても傷の処理まで行かなかった（閉じたシュルカー・盾・PvP の無い相手など）時の「誰の・どの矢の傷か」を捨てる。
        // 残ると、次の別の傷（火・落下・ほかの人の傷）がその矢の傷として entityHurt に出ていた（12/26 Earth の InvalidEntityError）
        crate::script::events::clear_damager();
        let _dim = crate::game::dim::enter(a.dim);
        let terrain = if a.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(a.dim).max(1) - 1] };
        a.age += 1;
        // 出た次の tick から見える（arrow_flags）
        if a.age == 2 {
            send_to(out, &a.viewers, &arrow_flags_packet(a));
        }
        if let Some(t) = a.ex.flight.as_mut() {
            *t = t.saturating_add(1);
        }
        // 撃った矢・投げたトライデントは、出た時に disappeared・2 tick 後（まだ飛んでいれば）reappeared の音（BDS 1.26.66。
        // 実体の種類つき。何の音かは分からないが BDS がそう送る）
        // （2 回動いたあとの位置で鳴らす = 3 tick めの頭。BDS 1.26.70.3 の位置と合う）
        if a.age == 3 && !a.stuck && a.ex.fireball == 0 && a.shooter.is_some() {
            let up = if a.ex.trident.is_some() { 0.175 } else { 0.125 };
            send_to(out, &a.viewers, &mob_sound("reappeared", [a.pos[0], a.pos[1] + up, a.pos[2]], arrow_type(a)));
        }
        // 矢は誰が撃っても 1200 tick 残る（BDS 1.26.70.3 12/24 bp/KaroDf1: サバイバル・クリエイティブ・無限の弓・スケルトン・ディスペンサー・スクリプトの
        // どれも 1200。前は人とディスペンサーの矢だけで、スケルトンとスクリプトの矢は刺さって 100 tick で消えた）。
        // サバイバルで投げたトライデントは時間では消えない（Java の ThrownTrident: 拾える物は tickDespawn しない。
        // 統合版も地面に刺さったまま残る）。12/13 Earth「投げたトライデントが 1 分で消える」。奈落へ落ちたものは下の in_void で消える
        // /kill は age を 2_000_000 にする（proj_remove）。時間では消えないトライデントも、これだけは消す（12/16 運営「thrown_trident が kill で消えない」）
        let forever = a.ex.trident.is_some() && !a.ex.creative && !a.ex.mob_thrown;
        // 奈落（下限の 16 マス下より下）では消える。忠誠のトライデントは消えずに、そこから持ち主へ戻る（BDS 1.26.70.3 12/24: 忠誠 III は −79.9 から
        // 26 tick で手に戻り、忠誠なしは −80 を越えると消えた。minecraft.wiki「Loyalty」: In Bedrock Edition, the trident returns after traveling
        // around 15 blocks in the void）
        let loyal = a.ex.trident.as_ref().is_some_and(|t| t.loyalty > 0);
        let fell = !a.ex.returning && crate::world::terrain_gen::in_void(a.pos[1]);
        if fell && loyal && owner_conn(a, sessions).and_then(|sh| sessions.get(&sh)).is_some_and(|s| !s.dead && s.dim == a.dim) {
            a.ex.returning = true;
            a.vel = [0.0; 3];
        } else if fell || a.age >= 2_000_000 || (!forever && a.age > 1200) {
            gone.push(a.rid);
            continue;
        }
        // 忠誠: 持ち主へ戻る（ブロックを通り抜ける）
        if a.ex.returning {
            // 持ち主は入り直していれば owner_key で探し直す（前は ConnId だけで、入り直すと「持ち主がいない」になってその場に落ちていた）
            let conn = owner_conn(a, sessions);
            let owner = conn.and_then(|sh| sessions.get(&sh).filter(|s| !s.dead && s.dim == a.dim).map(|s| (sh, s.position)));
            if conn.is_none() && !a.ex.creative && a.ex.trident.is_some() {
                // 持ち主が抜けた: 戻るのをやめて落ちる（刺さったら、ほかの人も拾える。持ち主が入ってきたら、また戻る。
                // Java の ThrownTrident も持ち主が居ないときは戻らず、地面に刺さった物は誰でも拾える）
                a.ex.returning = false;
                a.stuck = false;
                a.vel = [0.0; 3];
                continue;
            }
            let Some((sh, eye)) = owner else {
                // 持ち主がいない: その場に落とす
                if let Some(t) = a.ex.trident.as_ref().filter(|_| !a.ex.creative) {
                    ents.spawn_item(shared, sessions, out, t.item.clone(), a.pos, [0.0, 0.1, 0.0], 10);
                }
                gone.push(a.rid);
                continue;
            };
            let to = [eye[0] - a.pos[0], eye[1] - 0.6 - a.pos[1], eye[2] - a.pos[2]];
            let d = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
            if d < 1.5 {
                if let Some(t) = a.ex.trident.clone() {
                    // クリエイティブで投げた物は手元に残っているので返さない（増える）
                    if !a.ex.creative {
                        // 持ち物がいっぱいで入らなければ、足元に落とす（前は戻り値を見ずに消していて、トライデントが無くなった）
                        if !give_back(sessions.get_mut(&sh).unwrap(), shared, t.item.clone(), Some(t.slot)) {
                            ents.spawn_item(shared, sessions, out, t.item, a.pos, [0.0, 0.1, 0.0], 10);
                        }
                    }
                    out.broadcast_later(crate::game::entities::take_item_actor(a.rid, sessions[&sh].runtime_id));
                    let p = a.pos;
                    out.broadcast(sessions, &mob_sound("item.trident.return", p, "minecraft:player"), None);
                }
                gone.push(a.rid);
                continue;
            }
            let lvl = a.ex.trident.as_ref().map(|t| t.loyalty).unwrap_or(1) as f32;
            a.vel = [0, 1, 2].map(|i| a.vel[i] * 0.95 + to[i] / d * 0.05 * lvl.min(5.0) * 3.0);
            a.pos = [0, 1, 2].map(|i| a.pos[i] + a.vel[i]);
            a.stuck = false;
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            continue;
        }
        // 忠誠のトライデントの持ち主が、同じ次元に入っているか（入り直した・再起動のあとは owner_key で探す。居ないときは 20 tick に 1 回だけ探す）
        let owner_here = loyal
            && a.stuck
            && (a.shooter.is_some_and(|(sh, _, _)| sessions.get(&sh).is_some_and(|s| s.state == State::InGame)) || a.age % 20 == 0)
            && owner_conn(a, sessions).and_then(|sh| sessions.get(&sh)).is_some_and(|s| s.dim == a.dim);
        // 刺さっていたブロックが無くなった（ピストンで動いた・壊れた）: 外れてその場から落ちる
        // （BDS 1.26.70.3: 押されたブロックに刺さったトライデントは速さ 0 から落ちて、着いた所で item.trident.hit_ground。
        // 上向きのピストンの頭が縮むと、頭に乗っていた矢が落ちて bow.hit。前は宙に刺さったまま残っていた）
        if a.ex.pushed > 0 {
            a.ex.pushed -= 1;
        }
        a.ex.trap = a.ex.trap.saturating_sub(1);
        if a.ex.trident.is_some() && trapdoor_toggled_near(a, terrain, shared) {
            a.ex.trap = 4;
            a.ex.pushed = 4;
            a.ex.was_pushed = true;
        }
        let settling = a.ex.settle.is_some_and(|c| crate::game::redstone::steps().wrapping_sub(c) < SETTLE);
        if !settling {
            a.ex.settle = None;
        } else if a.ex.stuck_to.is_some_and(|b| touches(a.pos, b, terrain, shared)) {
            a.ex.stuck_check = false;
        }
        let loose = a.stuck && !settling && (!stuck_still(a, terrain, shared) || off_stuck_block(a, terrain, shared) || (a.ex.pushed == 0 && edited_near(a, terrain, shared)));
        if loose {
            a.stuck = false;
            a.vel = [0.0; 3];
            a.ex.loose_from = a.ex.stuck_to.take();
            a.ex.tumble = a.ex.trident.is_some() && !a.ex.lock_rot && a.ex.rot.is_some();
        }
        // ピストンで押されたトライデントは、触れたモブに傷を与える（12/16 運営「ピストンで押したトライデントでゾンビピグリンにダメージが入らない」。
        // ピストンのトライデントのトラップ。BDS では動かされたトライデントが当たった相手に 8 を与える）。刺さったまま滑るものも含む。
        // 同じ相手へ何度も入らないように、傷を受けた直後の守り（mb.hurt の immune）に任せる。当たってもトライデントは消えず、そのまま残る
        // 動かされている間（押された・トラップドアが動いてから 4 tick）だけ当たる。止まって刺さっているトライデントへモブが歩いて来ても当たらない
        // （wiki Mob grinder: tridents ... have the ability to hit mobs if they are moved after becoming lodged）。12/16 までは一度押されたらずっと当たっていた
        if a.ex.pushed > 0 && a.ex.trident.is_some() && !a.ex.spent {
            // 押されたトライデントの当たり: 座標の上下左右 0.25（12/16 運営「0.4/0.8 は大きすぎ。上下左右 0.25 に」。BDS の値は未測定）
            // トラップドアの開け閉めの直後だけ 0.5（12/16 資源2: 刺さった所からモブまで横 0.71・頭まで高さ 0.04 届かず入らなかった）
            // 12/16 運営の指定で、相手の箱 + 余白（trident_margin。刺さって時間の経った物は 0.3）に。前は 0.25・開け閉めの直後 0.5
            let m = trident_margin(a);
            let (phw, ph) = (m, m);
            let hit = list.iter().find(|(r, mb)| {
                mb.dead.is_none()
                    && mb.dim == a.dim
                    && **r != a.owner
                    && mb.hang.is_none()
                    && mb.stand.is_none()
                    // 押されたトライデントは乗り物を壊さない（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpU.js・CpU2.js: 箱が重なる所まで押しても残った。
                    // 投げて直に当てたときだけ壊れる: 下の道すじの調べ）
                    && mb.def().vehicle.is_none()
                    && {
                        let b = mob_box(mb);
                        a.pos[0] > b[0] - phw && a.pos[0] < b[3] + phw && a.pos[2] > b[2] - phw && a.pos[2] < b[5] + phw && a.pos[1] + ph > b[1] && a.pos[1] - ph < b[4]
                    }
            });
            if a.age % 20 == 0 {
                let near = list.iter().filter(|(_, mb)| mb.dim == a.dim && mb.dead.is_none()).map(|(r, mb)| (*r, mb.def().id.clone(), mb.pos, ((mb.pos[0] - a.pos[0]).powi(2) + (mb.pos[2] - a.pos[2]).powi(2)).sqrt())).filter(|x| x.3 < 3.0).min_by(|x, y| x.3.total_cmp(&y.3));
                crate::console::log(crate::console::Level::Info, &format!("[トライデント] 判定 rid={} 座標=({:.2},{:.2},{:.2}) 当たり={} 最寄りのモブ={:?}", a.rid, a.pos[0], a.pos[1], a.pos[2], hit.is_some(), near));
            }
            let owner = if hit.is_some() { owner_conn(a, sessions) } else { None };
            if let Some((&r, _)) = hit {
                // 傷は、ループのあと（モブを ents へ戻してから）に入れる。tick の間は、モブも飛んできた物もスクリプトから見えず、
                // アドオンの beforeEvents.entityHurt が getComponent で InvalidEntityError になり傷が取り消されていた（12/16 資源1。
                // 近接は mobs::lend で直してあり、矢・トライデントは未対応だった）
                let t = a.ex.trident.as_ref().unwrap();
                let src = owner.and_then(|sh| sessions.get(&sh)).map(crate::script::events::pdesc).unwrap_or(serde_json::Value::Null);
                let proj = serde_json::json!({ "id": a.rid.to_string(), "p": 0, "t": arrow_type(a), "l": a.pos, "d": a.dim });
                contacts.push(Contact { arrow: a.rid, mob: r, owner, looting: a.ex.looting, impaling: t.impaling, pos: a.pos, src, proj, viewers: a.viewers.clone() });
            }
        }
        // 外れた tick は動かず、重さもまだかけない（BDS 1.26.70.3: 支えが消えてから 2 tick めに 0.1 落ちる。KDS は 1 tick 早かった）。
        // この 1 tick のおかげで、2 tick だけ開くトラップドアの上のトライデントは、落ちる前に板が戻って同じ所に刺さり直す
        // （トラップドア版のピストントライデント。前は開くたびに 0.1 ずつ沈んで、2 回めで下へ抜けていた。12/22 #1610）
        if loose && a.ex.trident.is_some() {
            a.ex.loose_at = Some(crate::game::redstone::steps());
            continue;
        }
        if a.stuck {
            // 拾える範囲: 人の体の箱を横 1・上下 0.5 広げた箱と、刺さった物の箱（0.25 × 矢 0.25・トライデント 0.35）の重なり。
            // BDS 1.26.70.3（12/23・gt-ops/OpTr: 0.1 刻みで近づけた）: 足がトライデントより 0.8 上（矢 0.7）・横 1.4 まで拾えた。
            // 前は足元より 1.08 下まで拾え、1 マス下に刺さった物まで拾っていた（#1610）。はって進む間・泳ぐ間は体が低い（高さ 0.6）
            let (hw, h) = body_box(a);
            let near = |s: &Session| {
                let feet = s.position[1] - 1.62;
                (s.position[0] - a.pos[0]).abs() < 1.3 + hw && (s.position[2] - a.pos[2]).abs() < 1.3 + hw && a.pos[1] + h > feet - 0.5 && a.pos[1] < feet + s.body.height() + 0.5
            };
            // クリエイティブで撃った・投げた物は、クリエイティブの人が触れると消える（物は渡さない。バニラと同じ。12/7 運営）
            if a.ex.creative {
                if a.age > 10 && a.ex.trident.as_ref().is_none_or(|t| t.loyalty == 0) {
                    if let Some(s) = sessions.values().find(|s| s.state == State::InGame && !s.dead && s.game_mode == 1 && s.dim == a.dim && near(s)) {
                        out.broadcast_later(crate::game::entities::take_item_actor(a.rid, s.runtime_id));
                        gone.push(a.rid);
                    }
                }
                if owner_here && a.age > 5 {
                    a.ex.returning = true;
                }
                continue;
            }
            // 刺さった物を拾う（サバイバルのプレイヤーが 1 ブロック以内）。忠誠つきでも、持ち主が居なければ誰でも拾える
            if a.age > 10 && !a.ex.mob_thrown && (a.ex.pickup.is_some() || (a.ex.trident.is_some() && !owner_here)) {
                let taker = sessions.iter().find(|(_, s)| {
                    s.state == State::InGame && !s.dead && matches!(s.game_mode, 0 | 2) && near(s)
                });
                if let Some((&tid, _)) = taker {
                    let st = a.ex.trident.as_ref().map(|t| t.item.clone()).or_else(|| a.ex.pickup.clone()).unwrap();
                    let slot = a.ex.trident.as_ref().filter(|_| a.shooter.is_some_and(|x| x.0 == tid)).map(|t| t.slot);
                    let s = sessions.get_mut(&tid).unwrap();
                    if give_back(s, shared, st, slot) {
                        out.broadcast_later(crate::game::entities::take_item_actor(a.rid, s.runtime_id));
                        gone.push(a.rid);
                    }
                }
            }
            if owner_here && a.age > 5 {
                a.ex.returning = true;
            }
            continue;
        }
        // 遅れの取り戻し: 本体が遅れると、実体の tick をまとめて何回か → 信号の tick をまとめて何回か、の順に進む（main.rs）。
        // そのまま動かすと、2 tick で閉じるはずのトラップドアが開いたままの間に落ちてしまい、重いときだけ装置からトライデントが抜ける。
        // 外れてから 1 歩め（速さ 0）は信号が 1 tick、2 歩め（0.1 落ちる）は 2 tick 進んでから（遅れが無ければ、待つことはない）
        if let Some(c) = a.ex.loose_at {
            let need = if a.vel == [0.0; 3] { 1 } else { 2 };
            if crate::game::redstone::steps().wrapping_sub(c) < need {
                continue;
            }
            if need == 2 {
                a.ex.loose_at = None;
            }
        }
        if a.ex.tumble {
            a.ex.rot = a.ex.rot.map(|r| turn_step(r, a.vel));
        }
        let next = [a.pos[0] + a.vel[0], a.pos[1] + a.vel[1], a.pos[2] + a.vel[2]];
        // 体の箱・モブ・ブロックに当たるか（線分を 0.1 刻み）
        let speed = (a.vel[0] * a.vel[0] + a.vel[1] * a.vel[1] + a.vel[2] * a.vel[2]).sqrt();
        let steps = (speed / 0.1).ceil().max(1.0) as i32;
        let mut hit: Option<Hit2> = None;
        let mut hit_block = false;
        let mut hit_at = [0; 3];
        let mut stop = next;
        // この tick の道すじで最初に入るブロックの箱（道すじの割合・マス・入る点）
        let mut sweep = sweep_hit(terrain, shared, a.pos, a.vel, next);
        // モブとの当たりは、飛ぶ物の箱（矢 0.25×0.25・トライデント 0.25×0.35）とモブの箱の重なり。
        // BDS 1.26.70.3: トラップドアに刺さったトライデントが閉じて落ちると、横に立つハスク（z 4.6・幅 0.6、トライデント z 5.0）に当たって 8 の傷。
        // 前は点 ±0.1 で見ていて、ふちのモブに当たらなかった（トラップドアトライデントの装置が効かない）
        let (bhw, bh) = body_box(a);
        let (phw, ph) = (bhw.max(0.1), bh);
        // トライデントは点 + 余白（12/16 運営: 相手の当たり判定 + 2 tick 以内 0・6 tick 後 0.3）
        let tri = a.ex.trident.is_some().then(|| trident_margin(a));
        let (phw, ph) = tri.map(|m| (m, m)).unwrap_or((phw, ph));
        // 当たったあとのトライデント（spent）は、人・モブには当たらないが、ブロックには当たる（着地して刺さり、そこで spent が外れる）。
        // 12/16 23:53（df3c3f0f）〜12/17 は道すじの調べを丸ごと飛ばしていて、ブロックにも当たらず、床を抜けて奈落（y < -128）で
        // 消えていた（12/17 資源1 #1547: ピグトラのトライデントが、外れて落ちる途中でゾンビピグリンに当たって消えた。
        // 試験機でも、サバイバルでゾンビピグリンへ投げると 4 秒で消えた）
        let spent = a.ex.trident.is_some() && a.ex.spent;
        // モブの矢・火の玉もモブに当たる（BDS 1.26.70.3: スケルトン・ピリジャーの矢はゴーレムや村人に、ブレイズの玉はスノーゴーレムに当たる 12/22）。
        // ドラゴンの火の玉（3）は前のまま。撃った者が乗っている・乗せているモブには当てない
        let hits_mobs = !spent && a.ex.fireball != 3 || a.shooter.is_some() || a.ex.dispensed;
        let shooter_kind = list.get(&a.owner).map_or(("", false), |o| (o.def().id.as_str(), o.tamed));
        let (own_mount, reach) = (list.get(&a.owner).and_then(|o| o.mount), speed + 6.0);
        // この tick に届くモブだけ先に選ぶ（前は 0.1 ブロックごとに全部のモブを見ていた）
        let close: Vec<u64> = if hits_mobs && !spent {
            list.values().filter(|mb| mb.dim == a.dim && mb.dead.is_none() && (mb.pos[0] - a.pos[0]).abs() < reach + mb.def().width && (mb.pos[2] - a.pos[2]).abs() < reach + mb.def().width && Some(mb.rid) != own_mount && (a.shooter.is_some() || a.ex.dispensed || a.ex.fireball >= 4 || mb.mount != Some(a.owner) && mb.stand.is_none() && mb.hang.is_none() && mb.def().vehicle.is_none())).map(|mb| mb.rid).collect()
        } else {
            vec![]
        };
        'walk: for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let p = [a.pos[0] + a.vel[0] * t, a.pos[1] + a.vel[1] * t, a.pos[2] + a.vel[2] * t];
            for (&id, s) in sessions.iter().filter(|_| !spent) {
                if s.state != State::InGame || s.dead || !matches!(s.game_mode, 0 | 2) || s.dim != a.dim || a.ex.pierced.contains(&s.runtime_id) {
                    continue;
                }
                // 撃った本人には、出てすぐは当たらない
                if a.shooter.is_some_and(|(sh, _, _)| sh == id) && a.age < 5 {
                    continue;
                }
                // 人が撃った物は、当たってよくない人（pvp・ダンジョンのハンター PvP）をすり抜ける（12/20 #1547）
                if let Some((sh, _, _)) = a.shooter.filter(|(sh, _, _)| *sh != id) {
                    let ok = match sessions.get(&sh) {
                        Some(o) => crate::game::combat::pvp_allowed_by(shared, o, s, "projectile"),
                        None => crate::game::combat::pvp_allowed_unknown(shared),
                    };
                    if !ok {
                        continue;
                    }
                }
                let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                // プレイヤーの箱は幅 0.6・高さ 1.8。トライデントは箱 + 余白、ほかは前のまま（横 0.4・上下 0.1）
                let (pw, py) = tri.map(|m| (0.3 + m, m)).unwrap_or((0.4, 0.1));
                if (p[0] - f[0]).abs() < pw && (p[2] - f[2]).abs() < pw && p[1] > f[1] - py && p[1] < f[1] + 1.8 + py {
                    hit = Some(Hit2::Player(id));
                    stop = p;
                    break 'walk;
                }
            }
            // プレイヤー・ディスペンサーの矢はモブにも当たる。ラマの唾・ウィザーの頭蓋骨も（撃った者には当たらない）
            if !close.is_empty() {
                let h = close.iter().filter_map(|r| list.get_key_value(r)).find(|(r, mb)| {
                    let d = mb.def();
                    mb.dead.is_none() && mb.dim == a.dim && !a.ex.pierced.contains(r) && **r != a.owner && (a.ex.fireball < 6 || (d.id != super::wither::ID && mb.hang.is_none() && mb.stand.is_none()))
                        // ピストンに押されて外れたトライデントは、乗り物・防具立てを壊さない（BDS 1.26.70.3 12/23 #1560・gt-ops/src/CpU2.js: 箱が重なっても残る）
                        && !(tri.is_some() && a.ex.was_pushed && (d.vehicle.is_some() || mb.stand.is_some())) && {
                        let b = mob_box(mb);
                        // 余白はモブに当てやすくするための物。トロッコには飛ぶ物の体の箱だけで当てる（埋まったトロッコの上に刺さるトライデントは当たらない #1560）
                        let (phw, ph, low) = if super::cart::is_cart(mb) { (bhw, bh, 0.0) } else { (phw, ph, if tri.is_some() { ph } else { 0.0 }) };
                        p[0] > b[0] - phw && p[0] < b[3] + phw && p[2] > b[2] - phw && p[2] < b[5] + phw && p[1] + ph > b[1] && p[1] - low < b[4]
                    }
                });
                if let Some((&r, mb)) = h {
                    // 当たった所 = 道すじが相手の箱に入る点（BDS 1.26.70.3: 正面が 5.65 のラクダに bow.hit が 5.65 ちょうど）
                    let bx = mob_box(mb);
                    let e = super::thrown::entry(a.pos, a.vel, [0, 0, 0], bx, 1.0);
                    // 道すじがモブより先にブロックに入るなら、ブロックに当たる（下のブロックの調べへ）。前はモブを先に見ていて、
                    // 天井・壁に付いたシュルカーのそば（余白つきの箱）で当たると、当たった所が天井のブロックの中になり、
                    // 跳ね返ったトライデントがブロックの中から刺さって天井に止まった（12/18 #1545 Earth: 拾えない・宙に浮いて見える）
                    let km = e.map(|q| (0..3).map(|i| (q[i] - a.pos[i]).powi(2)).sum::<f32>().sqrt() / speed.max(1e-6)).unwrap_or(t);
                    if !sweep.is_some_and(|(kb, _, _)| kb < km) {
                        hit = Some(Hit2::Mob(r));
                        stop = e.unwrap_or(p);
                        break 'walk;
                    }
                }
            }
            let mut b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
            let mut inside = false;
            // 当たった所 = 道すじが箱に入る点（BDS 1.26.70.3: 床なら床の高さちょうど。thrown::entry）
            let mut enter = None;
            // 道すじが細い箱（フェンス・板ガラス・鉄格子の柱、トラップドア）のふちをかすめる所は 0.1 刻みの点では拾えないので、
            // この tick の道すじと箱の交わりを先に求めておき、そこまで来たら当てる（BDS 1.26.70.3: 斜め下から撃った矢・トライデントが
            // 上の段のフェンスの柱の下の面 y=3.00 に刺さる。KDS は柱を抜けて隣のマスの横の面に刺さっていた）
            if let Some((k, sb, e)) = sweep {
                if k <= t {
                    b = sb;
                    inside = true;
                    enter = Some(e);
                }
            }
            for bx in terrain.clip(shared, b).iter().filter(|_| !inside) {
                let l = [p[0] - b[0] as f32, p[1] - b[1] as f32, p[2] - b[2] as f32];
                if l[0] >= bx[0] && l[0] <= bx[3] && l[1] >= bx[1] && l[1] <= bx[4] && l[2] >= bx[2] && l[2] <= bx[5] {
                    if super::thrown::over(bx, b, a.pos, a.vel) {
                        continue;
                    }
                    inside = true;
                    enter = super::thrown::entry(a.pos, a.vel, b, *bx, t);
                    break;
                }
            }
            if inside {
                // 覚え（Terrain）が古くないか、刺さる前にワールドで確かめる（違えば覚えを捨てて読み直す）
                let real = shared.world().and_then(|w| w.block_at(b, &shared.blocks, shared.air, shared.fallback_block));
                let memo = terrain.block(shared, b);
                if real.is_some_and(|r| r != memo) {
                    eprintln!("矢: 地形の覚え違い {:?} 覚え={} 実際={}", b, shared.blocks.by_hash(memo).map(|x| x.name.as_str()).unwrap_or("?"), real.and_then(|r| shared.blocks.by_hash(r)).map(|x| x.name.as_str()).unwrap_or("?"));
                    terrain.clear();
                    // 先に求めた交わりは古い覚えから出したもの: 読み直した覚えで求め直す
                    sweep = sweep_hit(terrain, shared, a.pos, a.vel, next);
                    continue;
                }
                if crate::game::mobs::dbg() {
                    eprintln!("矢: ブロックに刺さった {:?} {} 年齢 {} 速さ {:.2}", b, shared.blocks.by_hash(memo).map(|x| x.name.as_str()).unwrap_or("?"), a.age, speed);
                }
                hit_block = true;
                hit_at = b;
                stop = enter.unwrap_or(p);
                break 'walk;
            }
        }
        // 出た tick には当てない（BDS 1.26.70.3: 1.2 ブロック先のアイアンゴーレム・1.5 ブロック先の壁でも、当たって消える・刺さるのは
        // 出た次の tick）。KDS は出た tick のうちに当てていたので、近くに当たると AddActor と RemoveActor（刺さりの位置）が
        // 同じ送りにまとまり、クライアントに矢が空中に残った（12/12 資源4）。BDS と同じく、この tick は当たる所まで動くだけにして
        // （BDS は出た tick に当たる所への MoveActorDelta）、次の tick にそこから当てる
        if a.age == 1 && (hit.is_some() || hit_block) {
            a.pos = stop;
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            continue;
        }
        // karo の projectileHit（before）: 取消すると当たらず、その場で消える（傷・刺さる・効果なし。script/kevents_dmg.rs）
        if (hit.is_some() || hit_block) && crate::script::kevents_dmg::wants_projectile() {
            use crate::script::events as se;
            let proj = serde_json::json!({ "id": a.rid.to_string(), "p": 0, "t": arrow_type(a), "l": stop, "d": a.dim });
            let src = match a.shooter {
                Some((sh, _, _)) => sessions.get(&sh).map(se::pdesc),
                None => list.get(&a.owner).map(se::mdesc),
            }
            .unwrap_or(serde_json::Value::Null);
            let ent = match hit {
                Some(Hit2::Mob(r)) => list.get(&r).map(se::mdesc),
                Some(Hit2::Player(id)) => sessions.get(&id).map(se::pdesc),
                _ => None,
            };
            let blk = (ent.is_none() && hit_block).then(|| (se::bdesc_at(shared, hit_at), hit_face(a.vel)));
            if crate::script::kevents_dmg::projectile_before(proj, src, a.dim, stop, a.vel, ent, blk) {
                gone.push(a.rid);
                continue;
            }
        }
        // karo の entityDamage の isCritical（会心の矢。殴った物は無し）
        if let Some(h) = &hit {
            let victim = match h {
                Hit2::Mob(r) => Some(*r),
                Hit2::Player(id) => sessions.get(id).map(|s| s.runtime_id),
            };
            if let Some(v) = victim {
                crate::script::kevents_dmg::hit(v, || serde_json::Value::Null, a.shooter.is_some_and(|x| x.1));
            }
        }
        // スクリプトの projectileHitEntity / projectileHitBlock（購読しているときだけ）
        {
            use crate::script::events::{self as se, k};
            let want_hit = (hit.is_some() || hit_block) && se::wants_any(&[k::PROJ_ENT, k::PROJ_BLOCK]);
            // 矢・トライデントが当たる傷の相手（damageSource.damagingEntity・damagingProjectile）
            // （火の玉・シュルカーの弾・唾も。BDS 1.26.70.3: ブレイズの傷は small_fireball つき。3 = ドラゴンの玉だけは傷が雲から）
            let want_dmg = hit.is_some() && a.ex.fireball != 3 && se::wants_any(&[k::HURT, k::HURT_B, k::DIE]);
            if want_hit || want_dmg {
            let proj = serde_json::json!({ "id": a.rid.to_string(), "p": 0, "t": arrow_type(a), "l": stop, "d": a.dim });
            let src = match a.shooter {
                Some((sh, _, _)) => sessions.get(&sh).map(se::pdesc),
                None => list.get(&a.owner).map(se::mdesc),
            }
            .unwrap_or(serde_json::Value::Null);
            if want_dmg {
                se::damager(src.clone(), Some(proj.clone()));
            }
            if want_hit {
            let ent = match hit {
                Some(Hit2::Mob(r)) => list.get(&r).map(se::mdesc),
                Some(Hit2::Player(id)) => sessions.get(&id).map(se::pdesc),
                _ => None,
            };
            let blk = if ent.is_none() && hit_block { Some((se::bdesc_at(shared, hit_at), hit_face(a.vel))) } else { None };
            se::projectile_hit(proj, src, a.dim, stop, a.vel, ent, blk);
            }
            }
        }
        // 傷: 矢は速さ × 2（切り上げ）、会心はさらに最大 +50%、力のエンチャントは 1 段 +25%（+25%）。トライデントは 8
        let rv = terrain_rand(a.rid, a.age);
        let arrow_dmg = |a: &Arrow, wet: bool| -> f32 {
            if let Some(t) = &a.ex.trident {
                return 8.0 + if wet { 2.5 * t.impaling as f32 } else { 0.0 };
            }
            let mut d = (speed * 2.0).ceil();
            if let Some((_, crit, power)) = a.shooter {
                if power > 0 {
                    d *= 1.0 + 0.25 * (power + 1) as f32;
                }
                if crit {
                    // 会心の上乗せは端数のまま（BDS 1.26.66: 満タンの矢は 6.3〜9.4 のようにばらつき、端数が付く。溜めきらない矢は整数。12/8 gt-join cmb）
                    d += rv * (d / 2.0 + 2.0);
                }
            }
            d
        };
        let mut done = false;
        let mut bounced = false;
        match hit {
            // シュルカーの弾は防具立てを壊さず、浮遊を付けるだけ（BDS 1.26.70.3 12/26 bp/KaroShk2・#1545: 27 発撃たせて 6 体とも残り、当たった
            // 物に levitation。前は矢と同じに 1 発で壊れた）
            Some(Hit2::Mob(r)) if a.ex.fireball == 4 && list.get(&r).is_some_and(|mb| mb.stand.is_some()) => {
                if let Some(mb) = list.get_mut(&r) {
                    mb.add_effect(crate::game::effects::LEVITATION, 0, 200, true, out);
                }
                send_to(out, &a.viewers, &mob_sound("bullet.hit", stop, "minecraft:shulker_bullet"));
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Mob(r)) if list.get(&r).is_some_and(|mb| mb.stand.is_some()) => {
                // 防具立て: 撃った人が殴ったのと同じ（撃った人がいなければすぐ壊れる）。矢は消えて bow.hit の音（BDS）
                let shooter = a.shooter.map(|(sh, _, _)| sessions.get(&sh).is_some_and(|s| s.game_mode == 1));
                if let Some(mb) = list.get_mut(&r) {
                    super::armor_stand::shot(mb, shooter, out);
                    send_to(out, &mb.viewers, &mob_sound("bow.hit", stop, "minecraft:arrow"));
                }
                a.ex.pierced.push(r);
                done = true;
            }
            Some(Hit2::Mob(r)) if a.ex.fireball >= 6 => {
                if let Some(mb) = list.get_mut(&r) {
                    super::wither::skull_hit_mob(mb, difficulty, out);
                }
                skulls.push((stop, a.owner, a.dim, a.ex.fireball == 7));
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Mob(r)) if a.ex.fireball > 0 => {
                // 火の玉・唾がモブに当たる（跳ね返した物・ラマの唾。BDS の impact_damage: 大 6 と爆発・小 5 と火・唾 1・弾 4 と浮遊・ドラゴンの火の玉は雲だけ）
                let player = a.shooter.map(|(sh, _, _)| (sh, 0));
                if let Some(mb) = list.get_mut(&r) {
                    let dmg = match a.ex.fireball {
                        1 => 6.0,
                        2 => 5.0,
                        4 => 4.0,
                        5 => 1.0,
                        _ => 0.0,
                    };
                    // 閉じたシュルカーに、シュルカーの弾は効かない（BDS 1.26.70.3 12/26 bp/KaroDup2: 傷 0）
                    let shut = a.ex.fireball == 4 && mb.def().id == super::shulker::ID && super::shulker::shut(mb);
                    if dmg > 0.0 && !shut {
                        let kb = if matches!(a.ex.fireball, 2 | 4) { 0.4 } else { 0.0 };
                        let h = Hit { player, fire: a.ex.fireball == 2, from: Some(a.pos), kb, cause: "projectile" };
                        if a.ex.fireball == 1 && player.is_some() {
                            mb.last_fireball = mb.age;
                        }
                        let dealt = mb.hurt(dmg, &h, out);
                        if dealt > 0.0 && a.ex.fireball == 2 {
                            mb.fire_ticks = mb.fire_ticks.max(100);
                            mb.meta_dirty = true;
                        }
                        if dealt > 0.0 && a.ex.fireball == 4 {
                            mb.add_effect(crate::game::effects::LEVITATION, 0, 200, true, out);
                            if mb.def().id == super::shulker::ID {
                                super::shulker::hurt(mb, true);
                            }
                        }
                        if dealt > 0.0 {
                            match player {
                                Some((sh, _)) => ai::on_hurt(mb, Some(sh), rng),
                                None => {
                                    mb.last_mob_hit = Some((shooter_kind.0, shooter_kind.1, mb.age));
                                    struck.push((a.owner, r));
                                }
                            }
                        }
                    }
                }
                match a.ex.fireball {
                    1 => blasts.push((stop, a.owner, a.dim)),
                    3 => breaths.push((stop, a.owner, a.dim)),
                    4 => send_to(out, &a.viewers, &mob_sound("bullet.hit", stop, "minecraft:shulker_bullet")),
                    _ => {}
                }
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Mob(r)) if a.ex.fireball == 0 && a.ex.trident.is_none() && list.get(&r).is_some_and(|mb| mb.def().id == super::shulker::ID && super::shulker::deflects(mb, "projectile", true)) => {
                // 閉じたシュルカーに矢は弾かれる（Java の Shulker.hurt。跳ね返って落ちる）
                bounced = true;
                a.ex.pierced.push(r);
                done = true;
            }
            Some(Hit2::Mob(r)) if a.ex.fireball == 0 && list.get(&r).is_some_and(|mb| mb.def().id == "minecraft:enderman") => {
                // エンダーマンには当たらない: 矢は通り抜け、エンダーマンは瞬間移動で逃げる（BDS 1.26.70.3。12/10 までは傷を受けていた）
                if let Some(mb) = list.get_mut(&r) {
                    mb.ai.tp_cd = 0;
                    mb.immune_until = mb.immune_until.max(mb.age + 10);
                }
                a.ex.pierced.push(r);
            }
            Some(Hit2::Mob(r)) if a.ex.flame && a.ex.fireball == 0 && list.get(&r).is_some_and(|mb| mb.def().id == "minecraft:tnt_minecart") => {
                // 火のついた矢は、TNT 付きトロッコをすぐ爆発させる（BDS 1.26.70.3 12/24 bp/KaroMc1: 当たった tick。火のない矢は 2 本で壊れるだけ）
                if let Some(mb) = list.get_mut(&r) {
                    mb.ai.fuse = 0;
                }
                a.ex.pierced.push(r);
                done = true;
            }
            Some(Hit2::Mob(r)) => {
                // 当たった音（BDS 1.26.66: 矢 bow.hit・トライデント item.trident.hit。12/8 gt-join cmb の音）
                // 音の出どころは飛んできた物（BDS 1.26.70.3: ent = minecraft:arrow / minecraft:thrown_trident）
                let (snd, who) = if a.ex.trident.is_some() { ("item.trident.hit", "minecraft:thrown_trident") } else { ("bow.hit", "minecraft:arrow") };
                send_to(out, &a.viewers, &mob_sound(snd, stop, who));
                if let Some(mb) = list.get_mut(&r) {
                    let wet = impaling_wet(mb, terrain, shared, raining);
                    let mut dmg = arrow_dmg(a, wet);
                    if mb.boss {
                        dmg = super::dragon::part_damage(mb, dmg, Some(stop));
                    }
                    let looting = a.ex.looting;
                    // 吹き飛ぶ向きは矢の飛ぶ向き（BDS 1.26.70.3: 拡散の斜めの矢でも、まっすぐ後ろへ飛ぶ）
                    let dir = [a.vel[0], a.vel[2]];
                    let h = Hit { player: a.shooter.map(|(sh, _, _)| (sh, looting)), fire: false, from: Some([mb.pos[0] - dir[0], mb.pos[1], mb.pos[2] - dir[1]]), kb: 0.0, cause: "projectile" };
                    let dealt = mb.hurt(dmg, &h, out);
                    // 傷が入らなかった矢（傷を受けた直後の守りなど）は、跳ね返って落ちる（BDS 1.26.70.3: 拡散のクロスボウの 3 本が同時に当たると、
                    // 傷と吹き飛びは 1 本ぶんで、残りの 2 本は 1.6 ブロック手前の床に落ちた。Java と同じ「速さ × −0.1」）
                    if dealt <= 0.0 && a.ex.trident.is_none() && mb.dead.is_none() && mb.health > 0.0 {
                        bounced = true;
                    }
                    // 衝撃（punch）: 0.64×段 がもう 1 回（I 0.84・II 1.48。12/10 までは 0.4+0.25×段 だった）
                    if dealt > 0.0 && a.ex.punch > 0 {
                        mb.knock(dir, 0.64 * a.ex.punch as f32);
                    }
                    if dealt > 0.0 && a.ex.flame {
                        mb.fire_ticks = mb.fire_ticks.max(100);
                        mb.meta_dirty = true;
                    }
                    if dealt > 0.0 {
                        for (eid, amp, tk) in tipped_effects(a.ex.tip) {
                            if crate::game::effects::is_instant(eid) {
                                // 即時ダメージは矢の傷のあと。守りが残っているので、矢の傷より大きい分だけ入る（BDS: 負傷 I の矢は上乗せなし・II は 12 との差）。
                                // BDS は傷の出来事（data 14）を 2 回送り、吹き飛びも 2 回重ねる（矢と合わせて 0.4→0.6→0.7）
                                let harm = (eid == crate::game::effects::INSTANT_DAMAGE) != mb.def().undead;
                                let n = if harm { 2 } else { 1 };
                                for _ in 0..n {
                                    if mb.instant(eid, amp, 1.0, true, Some(&h), out) <= 0.0 && harm {
                                        mb.bump("magic", dir, out);
                                    }
                                }
                            } else {
                                mb.add_effect(eid, amp, tk, true, out);
                            }
                        }
                    }
                    if dealt > 0.0 {
                        if let Some((sh, _, _)) = a.shooter {
                            mb.anger(Some(sh), rng, out);
                        } else if !a.ex.dispensed {
                            mb.last_mob_hit = Some((shooter_kind.0, shooter_kind.1, mb.age));
                            struck.push((a.owner, r));
                        }
                    }
                    if let (Some(t), Some((sh, _, _))) = (&a.ex.trident, a.shooter) {
                        if t.channeling && thunder {
                            strikes.push((mb.pos, a.dim, sh));
                        }
                    }
                }
                a.ex.pierced.push(r);
                done = a.ex.pierced.len() as i32 > a.ex.pierce;
            }
            Some(Hit2::Player(id)) if a.ex.fireball >= 6 => {
                // ウィザーの頭蓋骨: 8（難しさで変わる）とウィザーの効果、そこで爆発 1（wither.rs）
                let s = sessions.get_mut(&id).unwrap();
                if !survival::try_block(s, shared, a.pos, 8.0, false) {
                    super::wither::skull_hit_player(s, shared, difficulty);
                }
                skulls.push((stop, a.owner, a.dim, a.ex.fireball == 7));
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Player(_)) if a.ex.fireball == 3 => {
                // ドラゴンの火の玉: 傷は雲から（BDS の on_hit は雲だけ）
                breaths.push((stop, a.owner, a.dim));
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Player(id)) if a.ex.fireball >= 4 => {
                // シュルカーの弾: 4 と浮遊 10 秒（BP: impact_damage 4・levitation 200 tick）・ラマの唾: 1
                let s = sessions.get_mut(&id).unwrap();
                let bullet = a.ex.fireball == 4;
                let dmg = difficulty_scale(if bullet { 4.0 } else { 1.0 }, difficulty);
                if !survival::try_block(s, shared, a.pos, dmg, false) {
                    let src = survival::Source { key: "death.attack.mob", armour: true, resistance: true, fire: false, attacker: Some(format!("%entity.{}.name", a.owner_name)) };
                    if survival::hurt(s, shared, dmg, src) > 0.0 && bullet {
                        s.add_effect(crate::game::effects::LEVITATION, 0, 200, true);
                    }
                }
                if bullet {
                    send_to(out, &a.viewers, &mob_sound("bullet.hit", stop, "minecraft:shulker_bullet"));
                }
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Player(id)) if a.ex.fireball > 0 => {
                // 火の玉: 大は当たった所で爆発（傷は爆発から）＋ 6、小は 5 と 5 秒の火
                let s = sessions.get_mut(&id).unwrap();
                let dmg = difficulty_scale(if a.ex.fireball == 1 { 6.0 } else { 5.0 }, difficulty);
                if !survival::try_block(s, shared, a.pos, dmg, false) {
                    let src = survival::Source { key: "death.attack.fireball", armour: true, resistance: true, fire: a.ex.fireball == 2, attacker: Some(format!("%entity.{}.name", a.owner_name)) };
                    if survival::hurt(s, shared, dmg, src) > 0.0 && a.ex.fireball == 2 {
                        survival::set_on_fire(s, 100);
                    }
                }
                if a.ex.fireball == 1 {
                    blasts.push((stop, a.owner, a.dim));
                }
                gone.push(a.rid);
                continue;
            }
            Some(Hit2::Player(id)) => {
                send_to(out, &a.viewers, &mob_sound(if a.ex.trident.is_some() { "item.trident.hit" } else { "bow.hit" }, stop, ""));
                let dmg = arrow_dmg(a, raining);
                let s = sessions.get_mut(&id).unwrap();
                let rid = s.runtime_id;
                if survival::try_block(s, shared, a.pos, dmg, false) {
                    gone.push(a.rid);
                    continue;
                }
                let attacker = match a.shooter {
                    Some(_) => Some(a.owner_name.clone()),
                    None => Some(format!("%entity.{}.name", a.owner_name)),
                };
                let key = if a.ex.trident.is_some() { "death.attack.trident" } else { "death.attack.arrow" };
                let src = survival::Source { key, armour: true, resistance: true, fire: false, attacker };
                let dmg = if a.shooter.is_some() { dmg } else { difficulty_scale(dmg, difficulty) };
                let dealt = survival::hurt(s, shared, dmg, src);
                // 効能は傷が 0（耐性 V）でも付く（BDS 1.26.66 で撮った: 耐性 V で毒の矢 → 毒 112 tick）
                if !s.dead {
                    for (eid, amp, tk) in tipped_effects(a.ex.tip) {
                        s.add_effect(eid, amp, tk, true);
                    }
                }
                if dealt > 0.0 {
                    // 撃たれた人を信頼しているキツネ（critters.rs の defend）
                    super::tame::harmed(id, a.shooter.map_or(super::wither::Tgt::M(a.owner), |t| super::wither::Tgt::P(t.0)));
                    if a.ex.flame {
                        survival::set_on_fire(s, 100);
                    }
                    let (th, spikes) = survival::thorns(s, shared);
                    let spos = s.position;
                    let l = (a.vel[0] * a.vel[0] + a.vel[2] * a.vel[2]).sqrt().max(1e-3);
                    // BDS 1.26.66: 矢・トライデントで飛ぶのは 0.4/0.4（殴るのと同じ）。衝撃（punch）があると、もう 1 回 横 0.2 + 0.64×段・上 0.4 を送る
                    // （衝撃 I 0.84・II 1.48。12/8 gt-join cmb ranged）
                    let p = pk::set_actor_motion(rid, [a.vel[0] / l * 0.4, 0.4, a.vel[2] / l * 0.4], 0);
                    out.broadcast(sessions, &p, None);
                    if a.ex.punch > 0 {
                        let f = 0.2 + 0.64 * a.ex.punch as f32;
                        let p = pk::set_actor_motion(rid, [a.vel[0] / l * f, 0.4, a.vel[2] / l * f], 0);
                        out.broadcast(sessions, &p, None);
                    }
                    // 棘の鎧は撃った者へ
                    if th > 0.0 {
                        match a.shooter {
                            Some((sh, _, _)) => {
                                let name = sessions.get(&id).map(|x| x.identity.display_name.clone());
                                if let Some(o) = sessions.get_mut(&sh) {
                                    survival::hurt(o, shared, th, survival::Source { key: "death.attack.thorns", armour: true, resistance: true, fire: false, attacker: name });
                                    let at = [o.position[0], o.position[1] - 0.72, o.position[2]];
                                    for _ in 0..spikes {
                                        out.broadcast(sessions, &survival::thorns_sound(at), None);
                                    }
                                }
                            }
                            None => {
                                if let Some(mb) = list.get_mut(&a.owner) {
                                    mb.hurt(th, &Hit { player: Some((id, 0)), fire: false, from: None, kb: 0.0, cause: "thorns" }, out);
                                    for _ in 0..spikes {
                                        send_to(out, &mb.viewers, &survival::thorns_sound(mb.center()));
                                    }
                                }
                            }
                        }
                    }
                    if let (Some(t), Some((sh, _, _))) = (&a.ex.trident, a.shooter) {
                        if t.channeling && thunder {
                            strikes.push(([spos[0], spos[1] - 1.62, spos[2]], a.dim, sh));
                        }
                    }
                }
                a.ex.pierced.push(rid);
                done = a.ex.pierced.len() as i32 > a.ex.pierce;
            }
            None => {}
        }
        if hit.is_some() {
            if bounced {
                a.pos = stop;
                a.vel = [-a.vel[0] * 0.1, -a.vel[1] * 0.1, -a.vel[2] * 0.1];
                continue;
            }
            if !done {
                // 貫通: そのまま飛ぶ
                a.pos = next;
                a.vel = [a.vel[0] * 0.99, a.vel[1] * 0.99 - 0.05, a.vel[2] * 0.99];
                continue;
            }
            if a.ex.trident.is_some() {
                // トライデントは跳ね返って落ちる（忠誠なら戻る）。ブロックに触れるまで次の相手に当たらない
                a.ex.spent = true;
                a.pos = stop;
                // 縦は今の速さ × −0.1（BDS 1.26.70.3 で測った 12/18 #1545: 上向き 2.37 で天井のシュルカーに当たると −0.237、
                // 横向き 0.85 でアイアンゴーレムに当たると −0.085。Java の ThrownTrident.onHitEntity の multiply(-0.01, -0.1, -0.01) と同じ）。
                // 前は −0.1 に決め打ちしていた。BDS は当たった tick のうちに空気の抵抗（0.99）と重さ（0.1）を 1 回かけ、次の tick に
                // その速さで動く（天井のシュルカー: 当たった 153.379 → 153.093 → 152.710）。横は −0.01 倍のまま
                // （BDS は当たった相手の箱から押し出されるように 0.1 ほど外へ流れ、0.3〜0.4 遠くに落ちる。その押し出しは未実装）
                a.vel = [-a.vel[0] * 0.01 * 0.99, -a.vel[1] * 0.1 * 0.99 - 0.1, -a.vel[2] * 0.01 * 0.99];
                if a.ex.trident.as_ref().is_some_and(|t| t.loyalty > 0) {
                    a.ex.returning = true;
                }
                continue;
            }
            gone.push(a.rid);
            continue;
        }
        if hit_block && a.ex.fireball >= 6 {
            skulls.push((stop, a.owner, a.dim, a.ex.fireball == 7));
            gone.push(a.rid);
            continue;
        }
        // 飾り壺・コーラスの花を割った矢とトライデント、鍾乳石・つららを割ったトライデントは刺さらない: この tick は当たった所で止まり、次の tick から
        // そのままの速さで飛び続ける（BDS 1.26.70.3 12/24 bp/KaroPot1: 2.4 の矢は壺の面 .0625 で止まって、次に .0625 + 2.376。刺さった音は鳴り、
        // 矢の揺れ〔出来事 39〕は無い）。前は、矢は刺さって約 3 tick 後に落ち、トライデントは速さが 0.2 倍になって落ちていた
        let mut through = false;
        // 投げたトライデントが鍾乳石・つららに当たると壊す（当たったときの速さ > 0.6: Java 26.4 の SpeleothemBlock.onProjectileHit）
        if hit_block && !a.ex.returning && a.ex.trident.is_some() && speed > 0.6 && shared.body.gamerules.bool("projectilescanbreakblocks") {
            let rid = terrain.block(shared, hit_at);
            let may = match a.shooter {
                Some((sh, _, _)) => sessions.get(&sh).is_none_or(|s| crate::game::players::may_edit(s, shared, hit_at)),
                None => shared.body.gamerules.bool("mobgriefing"),
            };
            if may && crate::game::blocks::speleothem::is(crate::game::blocks::state::short(&shared.blocks, rid)) {
                spikes.push((hit_at, a.dim));
                through = true;
            }
        }
        if hit_block && !a.ex.returning {
            // 鐘に当たると鳴る
            let rid = terrain.block(shared, hit_at);
            super::bell::projectile_hit(sessions, shared, out, a.dim, hit_at, rid, a.vel);
            // 的ブロック: 矢・トライデントは 20 tick の信号（火の玉などは下で消える。8 tick）
            if crate::game::blocks::state::short(&shared.blocks, rid) == "target" {
                crate::game::redstone::target_hit(a.dim, hit_at, stop, a.ex.fireball == 0);
            }
            through |= crate::game::ticking::shot::hit(shared, a.dim, hit_at, rid, a.ex.flame || matches!(a.ex.fireball, 1 | 2)) && a.ex.fireball == 0;
            // 大きなドリップリーフの葉は、飛び道具が当たるとすぐ傾く（ticking/dripleaf.rs）
            if crate::game::blocks::state::short(&shared.blocks, rid) == "big_dripleaf" {
                crate::game::ticking::dripleaf::projectile_hit(a.dim, hit_at);
            }
        }
        if through {
            super::sculk::vibrate(a.dim, stop, a.shooter.map(|x| x.0), super::sculk::VKind::Projectile);
            let (snd, half) = if a.ex.trident.is_some() { ("item.trident.hit_ground", 0.175) } else { ("bow.hit", 0.125) };
            send_to(out, &a.viewers, &mob_sound(snd, stop, arrow_type(a)));
            if a.age <= 2 && a.shooter.is_some() {
                send_to(out, &a.viewers, &mob_sound("reappeared", [stop[0], stop[1] + half, stop[2]], arrow_type(a)));
            }
            a.pos = stop;
            let g = if a.ex.trident.is_some() { 0.1 } else { 0.05 };
            a.vel = [a.vel[0] * 0.99, a.vel[1] * 0.99 - g, a.vel[2] * 0.99];
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            continue;
        }
        if hit_block && a.ex.fireball > 0 {
            if a.ex.fireball == 4 {
                send_to(out, &a.viewers, &mob_sound("bullet.hit", stop, "minecraft:shulker_bullet"));
            }
            if a.ex.fireball == 1 {
                blasts.push((stop, a.owner, a.dim));
            }
            if a.ex.fireball == 3 {
                breaths.push((stop, a.owner, a.dim));
            }
            if a.ex.fireball == 2 {
                light_campfire(shared, a.dim, hit_at);
            }
            gone.push(a.rid);
            continue;
        }
        if hit_block {
            // 外れて落ちた物がピストンの頭（伸びている途中・伸びた頭）に入った: 音なしでその場に止まる
            // （BDS 1.26.70.3: 上向きのピストンで押し上げられたトライデント・矢は頭の中まで落ちて止まり、頭が縮むとまた落ちて刺さる音）
            let arm = a.ex.fireball == 0 && crate::game::blocks::state::short(&shared.blocks, terrain.block(shared, hit_at)).ends_with("piston_arm_collision");
            if arm {
                a.ex.rot = Some(arrow_rot(a));
                a.pos = stop;
                a.vel = [0.0; 3];
                a.stuck = true;
                a.ex.loose_at = None;
                a.ex.lock_rot = false;
                a.ex.tumble = false;
                send_to(out, &a.viewers, &pk::set_actor_motion(a.rid, [0.0; 3], 0));
                let mv = arrow_move(a, 0);
                send_to(out, &a.viewers, &mv);
                arrow_still(a, out);
                continue;
            }
            if a.ex.flame {
                light_campfire(shared, a.dim, hit_at);
            }
            // 火の矢で TNT に火がつくのは projectilescanbreakblocks が true のときだけ（12/22 BDS）
            if a.ex.flame && shared.body.gamerules.bool("projectilescanbreakblocks") {
                ignite.push((hit_at, a.dim));
            }
            // 刺さる向き = 飛んできた向き。前は出て 1〜2 tick で刺さると向きが決まる前に速さが 0 になり、どこへ投げても南向き・水平で刺さった
            // （BDS 1.26.70.3 12/22: 3 ブロック先のガラスへ北向きに投げて pitch −2.4・yaw −179.6）
            a.ex.rot = Some(arrow_rot(a));
            a.pos = stop;
            a.vel = [0.0; 3];
            a.stuck = true;
            a.ex.lock_rot = false;
            a.ex.tumble = false;
            if a.ex.trident.is_some() {
                a.ex.stuck_to = Some(hit_at);
                a.ex.loose_at = None;
                a.ex.spent = false;
                a.ex.pierced.clear();
            }
            let age_was = a.age;
            a.age = 0;
            // 刺さった振動（スカルクセンサー・ウォーデン）
            super::sculk::vibrate(a.dim, a.pos, a.shooter.map(|x| x.0), super::sculk::VKind::Projectile);
            send_to(out, &a.viewers, &pk::set_actor_motion(a.rid, [0.0; 3], 0));
            let mv = arrow_move(a, 2);
            send_to(out, &a.viewers, &mv);
            arrow_still(a, out);
            // 刺さった音（BDS 1.26.70.3: 矢 bow.hit・トライデント item.trident.hit_ground。どちらも物の種類つき）。
            // 矢は震える（出来事 39・data 7）。出て 2 tick 以内に刺さったら reappeared もここで（物の真ん中）
            let early = age_was <= 2 && a.shooter.is_some();
            if a.ex.trident.is_some() {
                let p = a.pos;
                send_to(out, &a.viewers, &mob_sound("item.trident.hit_ground", p, "minecraft:thrown_trident"));
                if early {
                    send_to(out, &a.viewers, &mob_sound("reappeared", [p[0], p[1] + 0.175, p[2]], "minecraft:thrown_trident"));
                }
            } else if a.ex.fireball == 0 {
                send_to(out, &a.viewers, &mob_sound("bow.hit", stop, "minecraft:arrow"));
                send_to(out, &a.viewers, &pk::actor_event(a.rid, 39, 7));
                if early {
                    send_to(out, &a.viewers, &mob_sound("reappeared", [stop[0], stop[1] + 0.125, stop[2]], "minecraft:arrow"));
                }
            }
            continue;
        }
        a.pos = next;
        if a.ex.fireball == 4 {
            // シュルカーの弾: 軸に沿って曲がりながら人を追う（shulker_steer。BDS 1.26.70.3 の位置の動きと同じ形）
            let to = a.ex.homing.and_then(|h| sessions.get(&h)).filter(|s| s.state == State::InGame && !s.dead && s.dim == a.dim).map(|s| s.position);
            match to {
                Some(t) => shulker_steer(a, terrain, shared, t, rng),
                None => a.vel[1] -= 0.04,
            }
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            if a.age > 200 || crate::world::terrain_gen::in_void(a.pos[1]) {
                gone.push(a.rid);
            }
            continue;
        }
        if a.ex.fireball == 5 {
            // ラマの唾: 重力 0.06・抵抗なし（llama_spit.json の gravity と inertia 1。BDS 1.26.70.3 12/24 bp/KaroAim1 も横の速さが変わらない）
            a.vel[1] -= 0.06;
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            if a.age > 100 || crate::world::terrain_gen::in_void(a.pos[1]) {
                gone.push(a.rid);
            }
            continue;
        }
        if a.ex.fireball > 0 {
            // 火の玉はまっすぐ
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            if a.age > 200 {
                gone.push(a.rid);
            }
            continue;
        }
        // 重さ: 矢 0.05・トライデント 0.1（thrown_trident.json の gravity。BDS 1.26.70.3 の tick ごとの位置と合う）
        let g = if a.ex.trident.is_some() { 0.1 } else { 0.05 };
        a.vel = [a.vel[0] * 0.99, a.vel[1] * 0.99 - g, a.vel[2] * 0.99];
        // 飛んでいる間は毎 tick 位置を送る（クライアント任せだと、その場で止まって見えることがある）。BDS 1.26.70.3 も毎 tick 位置だけで、速さ
        // （SetActorMotion）は送らない（12/24 bp/KaroAim1）。前は 2 tick に 1 回、位置と速さを送っていた
        let mv = arrow_move(a, 0);
        send_to(out, &a.viewers, &mv);
    }
    if lent {
        std::mem::swap(m, &mut ents.mobs);
    }
    crate::script::events::clear_damager();
    // ピストンのトライデントの傷（持ち主つき）。モブを ents へ戻し、スクリプトからモブ・トライデント・持ち主が見える形で入れる（lend と同じ）
    if !contacts.is_empty() {
        let lent = crate::script::active();
        if lent {
            std::mem::swap(m, &mut ents.mobs);
        }
        for c in contacts {
            let mobs = if lent { &mut ents.mobs } else { &mut *m };
            let Some(dim) = mobs.list.get(&c.mob).map(|mb| mb.dim) else { continue };
            let Mobs { list, terrain, terrain_x, .. } = &mut *mobs;
            let terrain = if dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
            let Some(mb) = list.get_mut(&c.mob) else { continue };
            let wet = {
                let _dim = crate::game::dim::enter(dim);
                impaling_wet(mb, terrain, shared, raining)
            };
            let dmg = 8.0 + if wet { 2.5 * c.impaling as f32 } else { 0.0 };
            {
                use crate::script::events as se;
                if c.owner.is_some() && se::wants_any(&[se::k::HURT, se::k::HURT_B, se::k::DIE]) {
                    se::damager(c.src.clone(), Some(c.proj.clone()));
                }
            }
            let h = Hit { player: c.owner.map(|sh| (sh, c.looting)), fire: false, from: Some([c.pos[0], mb.pos[1], c.pos[2]]), kb: 0.0, cause: "projectile" };
            let dealt = mb.hurt(dmg, &h, out);
            // 処理場で毎分 2,800 行になるので、調べるとき（KARO_DEBUG）だけ出す
            if std::env::var_os("KARO_DEBUG").is_some() {
                crate::console::log(crate::console::Level::Info, &format!("[トライデント] 傷 rid={} → モブ {} 傷={} 体力={}", c.arrow, c.mob, dealt, mb.health));
            }
            if dealt > 0.0 {
                send_to(out, &c.viewers, &mob_sound("item.trident.hit", c.pos, "minecraft:thrown_trident"));
            }
        }
        if lent {
            std::mem::swap(m, &mut ents.mobs);
        }
    }
    // 拾う動き（TakeItemActor）を消すより先に（落ちた物と同じ。消してからだとポップ音が鳴らない）
    out.flush_broadcasts(sessions);
    for rid in gone {
        if let Some(a) = m.arrows.remove(&rid) {
            send_to(out, &a.viewers, &pk::remove_actor(rid as i64));
            crate::script::events::proj_gone(rid, arrow_type(&a));
        }
    }
    for (b, dim) in ignite {
        let _dim = crate::game::dim::enter(dim);
        super::tnt::ignite_block(m, shared, sessions, out, rng, b, super::tnt::FUSE);
    }
    for (b, dim) in spikes {
        let _dim = crate::game::dim::enter(dim);
        // モブの tick の間、ents.mobs は空の仮置き（本物は m）。支えを失って落ちる列（falling）は m へ移す
        if crate::game::blocks::speleothem_hit(sessions, shared, b, out, ents, rng) {
            m.falling.extend(std::mem::take(&mut ents.mobs.falling));
        }
    }
    for (by, to) in struck {
        super::mobfight::revenge(m, by, to, out, rng);
    }
    for (p, dim, by) in strikes {
        // 雷雨があるのは地上だけ（前は次元を見ておらず、地上が雷雨の間にネザーで当てると、地上の同じ x・z に落ちた）
        if dim != 0 {
            continue;
        }
        let _dim = crate::game::dim::enter(dim);
        super::lightning::strike(m, shared, sessions, out, p, Some(by));
    }
    for (p, by, d) in blasts {
        let _dim = crate::game::dim::enter(d);
        let grief = shared.body.gamerules.bool("mobgriefing");
        super::explode(m, shared, ents, sessions, out, rng, p, 1.0, grief, difficulty, Some(by));
    }
    for (p, by, d, blue) in skulls {
        let _dim = crate::game::dim::enter(d);
        let grief = shared.body.gamerules.bool("mobgriefing");
        m.boom_max_res = Some(if blue { 4.0 } else { f32::MAX });
        super::explode(m, shared, ents, sessions, out, rng, p, 1.0, grief, difficulty, Some(by));
        m.boom_max_res = None;
    }
    for (p, by, d) in breaths {
        let _dim = crate::game::dim::enter(d);
        super::dragon::fireball_hit(m, shared, sessions, out, p, by);
    }
}

/// プレイヤーが飛び道具を殴った（UseItemOnEntity の攻撃）。飛び道具だったら true（ほかの処理へ回さない）。
/// BDS 1.26.66 の minecraft:projectile: 火の玉・小さい火の玉・ドラゴンの火の玉・ラマの唾は reflect_on_hurt（跳ね返る）、
/// トライデントは stop_on_hurt（止まって落ちる）、シュルカーの弾は destroy_on_hurt（壊れる）。矢は何も起きない。
/// 跳ね返すと、殴った人の向いている方へ、今の速さのまま飛ぶ。撃った者は殴った人になる（モブにも当たる）。
pub fn punch(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, _shared: &Shared, attacker: ConnId, target: u64, out: &mut Outbox) -> bool {
    if ents.mobs.thrown.contains_key(&target) {
        return super::thrown::punch(ents, sessions, attacker, target, out);
    }
    let Some(a) = ents.mobs.arrows.get_mut(&target) else { return false };
    let Some(s) = sessions.get(&attacker) else { return true };
    if s.dead || s.game_mode == 6 || s.dim != a.dim || a.stuck || a.ex.returning {
        return true;
    }
    let d2: f32 = (0..3).map(|i| (s.position[i] - a.pos[i]).powi(2)).sum();
    if d2 > 8.0 * 8.0 {
        return true;
    }
    match a.ex.fireball {
        1 | 2 | 3 | 5 => {
            let dir = look_dir(s.yaw, s.pitch, 0.0);
            let speed = (a.vel[0] * a.vel[0] + a.vel[1] * a.vel[1] + a.vel[2] * a.vel[2]).sqrt().max(0.1);
            a.vel = dir.map(|x| x * speed);
            a.shooter = Some((attacker, false, 0));
            a.owner = s.runtime_id;
            a.owner_name = s.identity.display_name.clone();
            a.age = 0;
            a.ex.pierced.clear();
            if crate::game::mobs::dbg() {
                eprintln!("飛び道具: {} を跳ね返した 速さ {:.2}", arrow_type(a), speed);
            }
            let mv = arrow_move(a, 0);
            send_to(out, &a.viewers, &mv);
            send_to(out, &a.viewers, &pk::set_actor_motion(a.rid, a.vel, 0));
        }
        4 => {
            // シュルカーの弾は壊れる（crit_particle_on_hurt）
            a.age = 2_000_000;
        }
        0 if a.ex.trident.is_some() => {
            a.vel = [0.0; 3];
            send_to(out, &a.viewers, &pk::set_actor_motion(a.rid, a.vel, 0));
        }
        _ => {}
    }
    true
}

/// 持ち物へ返す（slot が空ならそこへ）。入らなければ false。
fn give_back(s: &mut Session, shared: &Shared, st: Stack, slot: Option<u8>) -> bool {
    if s.game_mode == 1 {
        // クリエイティブは減らしていないので、返さない
        return true;
    }
    if let Some(sl) = slot {
        if s.inv.main.get(sl as usize).is_some_and(|x| x.is_none()) {
            s.inv.set(Inv::Main, sl as usize, Some(st));
            s.resend_slot(sl as usize);
            s.events.push(crate::game::session::Event::Equipment);
            return true;
        }
    }
    let (rest, touched) = s.inv.add(st, &shared.tables);
    for t in touched {
        s.resend_slot(t);
    }
    rest.is_none()
}

pub(super) fn terrain_rand(a: u64, b: u32) -> f32 {
    // よく混ぜる（12/10 までは掛けて 1 回ずらすだけで、続けて撃つと会心の上乗せが 0.75 ずつ増える並びになっていた）
    let mut x = a.wrapping_mul(0x9e3779b97f4a7c15) ^ (b as u64).wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

fn viewers_at(sessions: &HashMap<ConnId, Session>, p: [f32; 3]) -> HashSet<ConnId> {
    sessions.iter().filter(|(_, o)| o.state == State::InGame && o.wants_chunk((p[0].floor() as i32) >> 4, (p[2].floor() as i32) >> 4)).map(|(&i, _)| i).collect()
}

/// ディスペンサーが撃つ（矢・火の玉）。撃った者は無し
pub fn dispense(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, from: [f32; 3], vel: [f32; 3], mut ex: ArrowEx, out: &mut Outbox) -> u64 {
    ex.dispensed = true;
    if ex.fireball == 0 && ex.trident.is_none() {
        ex.tip = ex.pickup.as_ref().map(|p| p.meta).unwrap_or(0);
    }
    let rid = shared.next_entity_id();
    let viewers = viewers_at(sessions, from);
    let a = Arrow { rid, pos: from, vel, owner: 0, owner_name: "dispenser".into(), age: 0, stuck: false, viewers, shooter: None, ex, dim: crate::game::dim::current() };
    send_to(out, &a.viewers, &arrow_add(&a));
    crate::script::events::other_spawned(rid, arrow_type(&a), a.pos, a.dim);
    ents.mobs.arrows.insert(rid, a);
    rid
}

/// 向き（yaw に offset 度を足す）
fn look_dir(yaw: f32, pitch: f32, offset: f32) -> [f32; 3] {
    let (y, p) = ((yaw + offset).to_radians(), pitch.to_radians());
    [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

/// プレイヤーが弓を撃つ（power 0.1〜1）。矢は向いている方へ、速さ power × 3。
pub fn player_shoot(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, power: f32, out: &mut Outbox, rng: &mut Rng) {
    let Some(s) = sessions.get_mut(&id) else { return };
    let Some(arrow) = survival::take_arrow_stack(s, shared) else { return };
    let held = s.inv.held().cloned();
    let ench = held.as_ref().map(survival::enchantments).unwrap_or_default();
    let lvl = |e: i32| ench.iter().find(|x| x.0 == e).map(|x| x.1).unwrap_or(0);
    // 弓の耐久を 1 減らす
    if matches!(s.game_mode, 0 | 2) {
        if let (Some(h), Some(i)) = (held, shared.tables.by_name("minecraft:bow")) {
            let slot = s.inv.held_slot as usize;
            s.inv.set(Inv::Main, slot, survival::damage_stack(h, 1, i.durability));
            s.resend_slot(slot);
        }
    }
    let dir = look_dir(s.yaw, s.pitch, 0.0);
    let mut v = dir.map(|x| x * power * 3.0);
    for x in v.iter_mut() {
        *x += (rng.f32() - 0.5) * 0.0075 * 2.0;
    }
    // 出る所は目の 0.1 下（前へはずらさない）。音は足元 +0.9（BDS 1.26.70.3 で向き 3 通りを測った）
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0], eye[1] - 0.1, eye[2]];
    let body = [s.position[0], s.position[1] - 1.62 + 0.9, s.position[2]];
    // 無限・クリエイティブの矢は拾えない
    let pickup = (matches!(s.game_mode, 0 | 2) && lvl(22) == 0).then(|| {
        let mut a = arrow.clone();
        a.count = 1;
        a
    });
    let ex = ArrowEx { punch: lvl(20), flame: lvl(21) > 0, looting: lvl(14), pickup, creative: s.game_mode == 1, tip: arrow.meta, ..Default::default() };
    let rid = spawn_player_arrow(ents, sessions, shared, id, from, v, power >= 1.0, lvl(19), ex, out);
    let viewers = ents.mobs.arrows[&rid].viewers.clone();
    send_to(out, &viewers, &mob_sound("bow", body, ""));
}

#[allow(clippy::too_many_arguments)]
fn spawn_player_arrow(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, from: [f32; 3], v: [f32; 3], crit: bool, power: i32, ex: ArrowEx, out: &mut Outbox) -> u64 {
    let rid = shared.next_entity_id();
    let viewers = viewers_at(sessions, from);
    let name = sessions.get(&id).map(|s| s.identity.display_name.clone()).unwrap_or_default();
    let mut ex = ex;
    ex.owner_key = super::tame::owner_key(&sessions[&id]);
    let a = Arrow { rid, pos: from, vel: v, owner: sessions[&id].runtime_id, owner_name: name, age: 0, stuck: false, viewers, shooter: Some((id, crit, power)), ex, dim: sessions[&id].dim };
    if crate::game::mobs::dbg() {
        eprintln!("矢: 撃った {:?} 速さ {:?} 見る人 {}", a.pos, a.vel, a.viewers.len());
    }
    send_to(out, &a.viewers, &arrow_add(&a));
    // 出た時の音（BDS 1.26.66: 弓・クロスボウ・トライデントとも disappeared と実体の種類。2 tick 後の reappeared は tick_arrows）
    // （音の位置は出た所の 1.0 上。BDS 1.26.70.3）
    send_to(out, &a.viewers, &mob_sound("disappeared", [from[0], from[1] + 1.0, from[2]], arrow_type(&a)));
    crate::script::events::other_spawned(rid, arrow_type(&a), a.pos, a.dim);
    ents.mobs.arrows.insert(rid, a);
    rid
}

// ---- クロスボウ ----

/// 込めてある物（NBT の chargedItem）
pub fn charged(st: &Stack, t: &Tables) -> Option<Stack> {
    let c = st.nbt.as_ref()?.compound("chargedItem")?;
    crate::game::inventory::stack_from_nbt(c, t).map(|x| x.1)
}

/// 引き終わるまでの tick（25、高速装填 1 段 −5）
pub fn charge_ticks(st: &Stack) -> u64 {
    (25 - 5 * enchant::level(st, 35).clamp(0, 5)).max(0) as u64
}

/// クロスボウに込める（引き終わった）。込めたら true。
pub fn crossbow_load(s: &mut Session, shared: &Shared) -> bool {
    let slot = s.inv.held_slot as usize;
    let Some(mut bow) = s.inv.main[slot].clone() else { return false };
    if charged(&bow, &shared.tables).is_some() {
        return false;
    }
    // 花火・矢（オフハンドが先）、なければ持ち物の矢、クリエイティブは矢
    let Some(proj) = survival::take_crossbow_ammo(s, shared) else { return false };
    let mut tag = bow.nbt.clone().unwrap_or_default();
    let mut one = proj;
    one.count = 1;
    // 込めた物に Slot は付かない（BDS 1.26.70.3）
    let mut charged = crate::game::inventory::stack_to_nbt(&one, 0, &shared.tables, &shared.blocks);
    charged.0.retain(|(k, _)| k != "Slot");
    tag.insert("chargedItem", Value::Compound(charged));
    bow.nbt = Some(tag);
    s.inv.set(Inv::Main, slot, Some(bow));
    s.resend_slot(slot);
    s.events.push(crate::game::session::Event::Equipment);
    // 74 = 引き終わった（クライアントの見た目）
    s.queue(pk::actor_event(s.runtime_id, 74, 0));
    // crossbow.loading.end は引き終わった tick に鳴らす（survival.rs の tick_all）
    true
}

/// 込めた物を撃つ（矢か花火。拡散で 3 本、貫通）。
pub fn crossbow_shoot(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox, rng: &mut Rng) {
    let Some(s) = sessions.get_mut(&id) else { return };
    let slot = s.inv.held_slot as usize;
    let Some(mut bow) = s.inv.main[slot].clone() else { return };
    let Some(proj) = charged(&bow, &shared.tables) else { return };
    let multishot = enchant::level(&bow, 33) > 0;
    let pierce = enchant::level(&bow, 34);
    let firework = shared.tables.name(proj.id) == "minecraft:firework_rocket";
    // 込めた物を外し、耐久を減らす（矢 1・花火 3）
    if let Some(t) = bow.nbt.as_mut() {
        t.0.retain(|(k, _)| k != "chargedItem");
    }
    if bow.nbt.as_ref().is_some_and(|t| t.0.is_empty()) {
        bow.nbt = None;
    }
    let creative = s.game_mode == 1;
    let bow_looting = enchant::level(&bow, 14);
    let dur = shared.tables.info(bow.id).map(|i| i.durability).unwrap_or(464);
    let after = if creative { Some(bow) } else { survival::damage_stack(bow, if firework { 3 } else { 1 }, dur) };
    s.inv.set(Inv::Main, slot, after);
    s.resend_slot(slot);
    s.events.push(crate::game::session::Event::Equipment);
    let (yaw, pitch, pos, feet) = (s.yaw, s.pitch, crate::game::survival::eye_pos(s, shared), s.position[1] - 1.62);

    let offsets: &[f32] = if multishot { &[0.0, -10.0, 10.0] } else { &[0.0] };
    for (i, off) in offsets.iter().enumerate() {
        let dir = look_dir(yaw, pitch, *off);
        if firework {
            // 花火は目の高さから（BDS 1.26.70.3）
            super::firework::launch_shot(ents, sessions, shared, id, pos, dir, proj.nbt.clone(), out, rng);
        } else {
            let pickup = (!creative && i == 0).then(|| proj.clone());
            let ex = ArrowEx { pierce, pickup, looting: bow_looting, creative: creative && i == 0, tip: proj.meta, ..Default::default() };
            let mut v = dir.map(|x| x * 3.15);
            for x in v.iter_mut() {
                *x += (rng.f32() - 0.5) * 0.0075;
            }
            // 矢は目の 0.1 下から（前へはずらさない。BDS 1.26.70.3）
            spawn_player_arrow(ents, sessions, shared, id, [pos[0], pos[1] - 0.1, pos[2]], v, true, 0, ex, out);
        }
    }
    // 音は足元 +0.9
    out.broadcast(sessions, &mob_sound("crossbow.shoot", [pos[0], feet + 0.9, pos[2]], ""), None);
}

// ---- トライデント ----

/// トライデントを投げる（手から離す。忠誠なら戻ってくる）。
pub fn throw_trident(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    let slot = s.inv.held_slot;
    let Some(item) = s.inv.main[slot as usize].clone() else { return };
    if shared.tables.name(item.id) != "minecraft:trident" {
        return;
    }
    let dur = shared.tables.info(item.id).map(|i| i.durability).unwrap_or(250);
    let creative = s.game_mode == 1;
    let thrown = if creative { Some(item.clone()) } else { survival::damage_stack(item.clone(), 1, dur) };
    let Some(thrown) = thrown else {
        // 投げたら壊れた
        s.inv.set(Inv::Main, slot as usize, None);
        s.resend_slot(slot as usize);
        s.events.push(crate::game::session::Event::Equipment);
        return;
    };
    if !creative {
        s.inv.set(Inv::Main, slot as usize, None);
        s.resend_slot(slot as usize);
        s.events.push(crate::game::session::Event::Equipment);
    }
    let thrown_for_looting = thrown.clone();
    let t = Trident { loyalty: enchant::level(&thrown, 31), channeling: enchant::level(&thrown, 32) > 0, impaling: enchant::level(&thrown, 29), slot, item: thrown };
    let dir = look_dir(s.yaw, s.pitch, 0.0);
    // BDS 1.26.70.3: 目の 0.1 下から、速さ 4（thrown_trident.json の power 4。12/10 までは Java の 2.5 だった）。音は足元 +0.9
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0], eye[1] - 0.1, eye[2]];
    let body = [s.position[0], s.position[1] - 1.62 + 0.9, s.position[2]];
    let ex = ArrowEx { trident: Some(t), looting: enchant::level(&thrown_for_looting, 14), creative, flight: Some(0), ..Default::default() };
    spawn_player_arrow(ents, sessions, shared, id, from, dir.map(|x| x * 4.0), false, 0, ex, out);
    out.broadcast(sessions, &mob_sound("item.trident.throw", body, ""), None);
}


// ---- 飛び道具をエンティティとして（スクリプトの Entity・コマンドの @e） ----

/// 飛び道具の今のようす（矢・火の玉・トライデント・投げた物・釣りの浮き）
pub struct ProjView {
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub dim: i32,
    pub ty: &'static str,
    /// 撃った・投げたプレイヤー
    pub owner_conn: Option<ConnId>,
    /// 撃ったモブ（runtime id）
    pub owner_mob: Option<u64>,
}

impl ProjView {
    /// 当たり箱の幅と高さ（落ちるブロック 0.98・雲 0.6×1.8 は BDS 1.26.70.3 の getAABB 12/23・bp/OpVa）
    pub fn body(&self) -> (f32, f32) {
        match self.ty {
            "minecraft:falling_block" | "minecraft:tnt" => (0.98, 0.98),
            "minecraft:area_effect_cloud" => (0.6, 1.8),
            super::evoker::FANG => (1.0, 0.8),
            _ => (0.25, 0.25),
        }
    }

    /// 家族（BDS 1.26.70.3 12/23・bp/OpVa: オーブは inanimate だけ・落ちるブロックと雲は何も無い）
    pub fn has_family(&self, f: &str) -> bool {
        match self.ty {
            crate::game::xp::ORB_ID => f == "inanimate",
            _ if self.unlisted() => false,
            _ => f == "arrow" || f == "projectile" || f == "inanimate",
        }
    }

    /// 飛び道具ではない物（落ちるブロック・雲・エンダーアイ・エヴォーカーの牙）。家族は無い
    fn unlisted(&self) -> bool {
        matches!(self.ty, "minecraft:falling_block" | "minecraft:area_effect_cloud" | super::eye::EYE_ID | super::evoker::FANG)
    }

    /// 名前の無い物として "" に合うか（同じ測定で、オーブ・落ちるブロック・雲は name: "" に入った）
    pub fn blank_name(&self) -> bool {
        self.ty == crate::game::xp::ORB_ID || self.unlisted()
    }
}

impl Mobs {
    /// 飛び道具なら、そのようす
    pub fn proj(&self, r: u64) -> Option<ProjView> {
        if let Some(a) = self.arrows.get(&r) {
            if a.age > 1_000_000 {
                return None;
            }
            let owner_conn = a.shooter.map(|s| s.0);
            let owner_mob = (owner_conn.is_none() && a.owner != 0 && self.list.contains_key(&a.owner)).then_some(a.owner);
            return Some(ProjView { pos: a.pos, vel: a.vel, dim: a.dim, ty: arrow_type(a), owner_conn, owner_mob });
        }
        if let Some(t) = self.thrown.get(&r) {
            let owner_conn = (t.owner != ConnId::MAX).then_some(t.owner);
            return Some(ProjView { pos: t.pos, vel: t.vel, dim: t.dim, ty: t.kind.entity(), owner_conn, owner_mob: None });
        }
        if let Some(h) = self.hooks.get(&r) {
            return Some(ProjView { pos: h.pos, vel: h.velocity(), dim: h.dim, ty: "minecraft:fishing_hook", owner_conn: Some(h.owner), owner_mob: None });
        }
        // 火のついた TNT も @e・getEntities に入る
        if let Some(t) = self.tnt.get(&r).filter(|t| !t.gone) {
            return Some(ProjView { pos: t.pos, vel: t.vel, dim: t.dim, ty: "minecraft:tnt", owner_conn: None, owner_mob: None });
        }
        // 花火のロケットも @e・getEntities・spawnEntity の返り値に入る
        if let Some(k) = self.rockets.get(&r) {
            return Some(k.view());
        }
        // 落ちるブロック・効果の雲（BDS 1.26.70.3 12/23・bp/OpVa: getEntities・@e に入る。位置は箱の底。経験値オーブは Entities::proj）
        if let Some(f) = self.falling.get(&r) {
            return Some(ProjView { pos: f.pos, vel: f.vel, dim: f.dim, ty: "minecraft:falling_block", owner_conn: None, owner_mob: None });
        }
        if let Some(c) = self.clouds.get(&r) {
            return Some(ProjView { pos: c.pos, vel: c.vel, dim: c.dim, ty: "minecraft:area_effect_cloud", owner_conn: None, owner_mob: None });
        }
        // 投げたエンダーアイ（同 bp/OpVc）
        if let Some(e) = self.eyes.iter().find(|e| e.rid == r) {
            return Some(ProjView { pos: e.pos, vel: e.vel, dim: e.dim, ty: super::eye::EYE_ID, owner_conn: None, owner_mob: None });
        }
        // エヴォーカーの牙（12/24・bp/KaroCs2: 出てから消えるまで 10 tick の間 isValid が true）
        if let Some((_, pos, dim)) = self.magic.seen().find(|f| f.0 == r) {
            return Some(ProjView { pos, vel: [0.0; 3], dim, ty: super::evoker::FANG, owner_conn: None, owner_mob: None });
        }
        None
    }

    /// 落ちるブロック・雲・エンダーアイ・エヴォーカーの牙をその場で消す（remove()・kill()・/kill）
    pub fn light_remove(&mut self, r: u64, out: &mut Outbox, died: bool) -> bool {
        let Some(p) = self.proj(r).filter(|p| p.unlisted()) else { return false };
        crate::script::events::light_removing(r, p.ty, p.pos, p.dim, died);
        let eye = self.eyes.iter().position(|e| e.rid == r);
        let viewers = self.falling.remove(&r).map(|f| f.viewers).or_else(|| self.clouds.remove(&r).map(|c| c.viewers)).or_else(|| eye.map(|i| self.eyes.swap_remove(i).viewers)).or_else(|| self.magic.take(r)).unwrap_or_default();
        send_to(out, &viewers, &pk::remove_actor(r as i64));
        true
    }

    /// 飛び道具の番号（@e・getEntities）
    pub fn proj_ids(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.arrows.values().filter(|a| a.age <= 1_000_000).map(|a| a.rid).collect();
        v.extend(self.thrown.keys().copied());
        v.extend(self.hooks.keys().copied());
        v.extend(self.tnt.values().filter(|t| !t.gone).map(|t| t.rid));
        v.extend(self.rockets.keys().copied());
        v.extend(self.falling.keys().copied());
        v.extend(self.clouds.keys().copied());
        v.extend(self.eyes.iter().map(|e| e.rid));
        v.extend(self.magic.seen().map(|f| f.0));
        v
    }

    /// 消す（次の tick で消える）。釣りの浮きは竿の側で消すので消さない
    pub fn proj_remove(&mut self, r: u64) -> bool {
        if let Some(a) = self.arrows.get_mut(&r) {
            a.age = 2_000_000;
            return true;
        }
        if let Some(t) = self.thrown.get_mut(&r) {
            t.discard();
            return true;
        }
        if let Some(t) = self.tnt.get_mut(&r) {
            t.gone = true;
            return true;
        }
        if let Some(k) = self.rockets.get_mut(&r) {
            k.discard();
            return true;
        }
        false
    }

    /// 速さを変える（ProjectileComponent.shoot・applyImpulse・clearVelocity）
    pub fn proj_set_vel(&mut self, r: u64, v: [f32; 3]) -> bool {
        if let Some(a) = self.arrows.get_mut(&r) {
            a.vel = v;
            a.stuck = false;
            return true;
        }
        if let Some(t) = self.thrown.get_mut(&r) {
            t.vel = v;
            return true;
        }
        if let Some(f) = self.falling.get_mut(&r) {
            f.vel = v;
            return true;
        }
        if let Some(k) = self.rockets.get_mut(&r) {
            k.vel = v;
            return true;
        }
        // 雲は速さを持つだけで動かない（BDS 1.26.70.3 12/23・bp/OpVa）
        if let Some(c) = self.clouds.get_mut(&r) {
            c.vel = v;
            return true;
        }
        if let Some(e) = self.eyes.iter_mut().find(|e| e.rid == r) {
            e.vel = v;
            return true;
        }
        false
    }

    /// 動かす（teleport）
    pub fn proj_move(&mut self, r: u64, pos: [f32; 3], out: &mut Outbox) -> bool {
        if let Some(f) = self.falling.get_mut(&r) {
            // 速さは落ち始めに戻る（BDS: 6 上へ飛ばすと 106 → 105.96 → 105.88）
            (f.pos, f.vel) = (pos, [0.0, -0.0392, 0.0]);
            return true;
        }
        if let Some(c) = self.clouds.get_mut(&r) {
            (c.pos, c.vel) = (pos, [0.0; 3]);
            send_to(out, &c.viewers, &crate::proto::packets_cmd::move_actor_absolute(r, pos, 2));
            return true;
        }
        if let Some(e) = self.eyes.iter_mut().find(|e| e.rid == r) {
            (e.pos, e.vel) = (pos, [0.0; 3]);
            return true;
        }
        if let Some(a) = self.arrows.get_mut(&r) {
            a.pos = pos;
            a.ex.stuck_to = None;
            return true;
        }
        if let Some(t) = self.thrown.get_mut(&r) {
            t.pos = pos;
            return true;
        }
        if let Some(t) = self.tnt.get_mut(&r) {
            t.pos = pos;
            return true;
        }
        if let Some(k) = self.rockets.get_mut(&r) {
            k.pos = pos;
            return true;
        }
        false
    }

    /// 撃った者を変える（ProjectileComponent.owner）。プレイヤーなら (接続, runtime id, 名前)、モブなら runtime id
    pub fn proj_set_owner(&mut self, r: u64, player: Option<(ConnId, u64, String)>, mob: Option<(u64, String)>) -> bool {
        // 雪玉・卵・ウィンドチャージ・パールなど。12/25 までは矢だけで、投げた物は決めた者が投げたことにならなかった（BDS 1.26.70.3
        // 12/25 bp/KaroMsH1: 人を owner にした雪玉・卵・ウィンドチャージが心臓のクリーキングに当たると、樹脂が付く）
        if let Some(t) = self.thrown.get_mut(&r) {
            t.set_owner(player.map(|p| (p.0, p.1)).or(mob.map(|m| (ConnId::MAX, m.0))));
            return true;
        }
        let Some(a) = self.arrows.get_mut(&r) else { return false };
        match (player, mob) {
            (Some((c, rid, name)), _) => {
                let (crit, power) = a.shooter.map(|s| (s.1, s.2)).unwrap_or((false, 0));
                a.shooter = Some((c, crit, power));
                a.owner = rid;
                a.owner_name = name;
            }
            (None, Some((rid, id))) => {
                a.shooter = None;
                a.owner = rid;
                a.owner_name = id.trim_start_matches("minecraft:").to_string();
            }
            (None, None) => {
                a.shooter = None;
                a.owner = 0;
            }
        }
        true
    }
}

/// スクリプトの spawnEntity・/summon で矢・火の玉を出す（止まった状態。shoot で飛ぶ）
pub fn spawn_plain(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, ty: &str, pos: [f32; 3], out: &mut Outbox) -> Option<u64> {
    let fireball = match ty.trim_start_matches("minecraft:") {
        "arrow" => 0,
        "fireball" => 1,
        "small_fireball" => 2,
        "dragon_fireball" => 3,
        _ => return None,
    };
    let rid = shared.next_entity_id();
    let viewers = viewers_at(sessions, pos);
    let ex = ArrowEx { fireball, ..Default::default() };
    let a = Arrow { rid, pos, vel: [0.0; 3], owner: 0, owner_name: "arrow".into(), age: 0, stuck: false, viewers, shooter: None, ex, dim: crate::game::dim::current() };
    send_to(out, &a.viewers, &arrow_add(&a));
    crate::script::events::other_spawned(rid, arrow_type(&a), a.pos, a.dim);
    ents.mobs.arrows.insert(rid, a);
    Some(rid)
}

/// 入ってきた向きの面（0 下・1 上・2 北・3 南・4 西・5 東）。projectileHitBlock の blockFace
pub(crate) fn hit_face(v: [f32; 3]) -> i32 {
    let (ax, ay, az) = (v[0].abs(), v[1].abs(), v[2].abs());
    if ay >= ax && ay >= az {
        if v[1] < 0.0 { 1 } else { 0 }
    } else if ax >= az {
        if v[0] > 0.0 { 4 } else { 5 }
    } else if v[2] > 0.0 {
        2
    } else {
        3
    }
}

// ---- チャンクの実体の記録へ保存・読み戻し（BDS 1.26.70.3 と同じ形） ----
//
// BDS は刺さったトライデント（minecraft:thrown_trident）も矢（minecraft:arrow）もチャンクの実体として保存し、再起動のあとも残る
// （12/13 BDS 1.26.70.3 で撮った）。KDS は ents.mobs.arrows を保存していなかったので、2 時間ごとの再起動で投げたトライデントが消えた。
// 鍵: identifier・UniqueID・Pos・Motion・Rotation（[yaw, pitch]）・OwnerID/OwnerNew（持ち主の UniqueID）・player・isCreative・
// StuckToBlockPos（刺さっていなければ [0,0,0]）・CollisionPos・Trident（品。Slot なし）・favoredSlot・auxValue（効能）・enchant*。
// KDS だけの鍵: KaroAge（経った tick）・KaroPickup（拾ったときに渡す矢の品）・KaroDispensed（ディスペンサーが撃った）・
// KaroStuck（StuckToBlockPos が本当に刺さったマス）。忠誠などは Trident の品のエンチャントから

/// 保存する飛び道具の種類
pub(super) fn is_saved_id(id: &str) -> bool {
    matches!(id, "minecraft:thrown_trident" | "minecraft:arrow")
}

/// 保存するか: 火の玉などでない矢・トライデント（モブの矢も BDS は保存するが、KDS では 5 秒で消えるので残さない）。
/// ディスペンサーが撃った物も残す（BDS 1.26.70.3 で止めて起こすと、刺さったトライデントも矢も同じ所に残る。12/22 #1610 までは
/// 外していて、再起動・本体の入れ替えのたびに装置のトライデントが消えていた）
pub(super) fn savable(a: &Arrow) -> bool {
    a.ex.fireball == 0 && (a.ex.trident.is_some() || a.ex.pickup.is_some() || a.ex.creative)
}

pub(super) fn arrow_chunk(a: &Arrow) -> (i32, i32) {
    ((a.pos[0].floor() as i32) >> 4, (a.pos[2].floor() as i32) >> 4)
}

fn fl(v: &[f32]) -> Value {
    Value::List(5, v.iter().map(|&x| Value::Float(x)).collect())
}

pub(super) fn save_nbt(a: &Arrow, shared: &Shared, tags: &[String]) -> Compound {
    let mut c = Compound::new();
    let ty = arrow_type(a);
    let r = a.ex.rot.unwrap_or_else(|| arrow_rot(a));
    c.insert("identifier", Value::String(ty.to_string()));
    let defs: Vec<&str> = if a.ex.trident.is_some() { vec!["+minecraft:thrown_trident"] } else if a.ex.owner_key != 0 { vec!["+minecraft:arrow", "+minecraft:player_arrow"] } else { vec!["+minecraft:arrow"] };
    c.insert("definitions", Value::List(8, defs.into_iter().map(|d| Value::String(d.into())).collect()));
    c.insert("UniqueID", Value::Long(a.rid as i64));
    c.insert("Pos", fl(&a.pos));
    // 外れて落ち始めるのを待っている間（まだ動いていない）は、刺さっている物として書く
    let from = a.ex.loose_from.filter(|_| !a.stuck && a.ex.loose_at.is_some());
    c.insert("Motion", fl(if a.stuck || from.is_some() { &[0.0; 3] } else { &a.vel }));
    c.insert("Rotation", fl(&[r[1], r[0]]));
    let owner = if a.ex.owner_key != 0 { a.ex.owner_key } else { -1 };
    c.insert("OwnerID", Value::Long(owner));
    c.insert("OwnerNew", Value::Long(owner));
    c.insert("TargetID", Value::Long(-1));
    c.insert("player", Value::Byte((a.ex.owner_key != 0) as i8));
    c.insert("isCreative", Value::Byte(a.ex.creative as i8));
    c.insert("OnGround", Value::Byte(a.stuck as i8));
    c.insert("HasLeftOwner", Value::Byte(1));
    c.insert("IsGlobal", Value::Byte(1));
    c.insert("Sitting", Value::Byte(0));
    c.insert("FallDistance", Value::Float(0.0));
    // 刺さったブロック: 最後に飛んでいた向きへ少し進んだ所
    let stuck_at = if let Some(b) = a.ex.stuck_to.filter(|_| a.stuck).or(from) {
        // 本当に刺さったマス（向きから出したおよそではない）の印
        c.insert("KaroStuck", Value::Byte(1));
        b
    } else if a.stuck {
        let (p, y) = (r[0].to_radians(), r[1].to_radians());
        let d = [y.sin() * p.cos(), p.sin(), y.cos() * p.cos()];
        [0, 1, 2].map(|i| (a.pos[i] + d[i] * 0.1).floor() as i32)
    } else {
        [0; 3]
    };
    c.insert("StuckToBlockPos", Value::List(3, stuck_at.iter().map(|&v| Value::Int(v)).collect()));
    c.insert("CollisionPos", fl(&a.pos));
    c.insert("Tags", Value::List(8, tags.iter().map(|t| Value::String(t.clone())).collect()));
    if let Some(t) = &a.ex.trident {
        let mut it = crate::game::inventory::stack_to_nbt(&t.item, 0, &shared.tables, &shared.blocks);
        it.0.retain(|(k, _)| k != "Slot");
        c.insert("Trident", Value::Compound(it));
        c.insert("favoredSlot", Value::Int(t.slot as i32));
    } else {
        c.insert("auxValue", Value::Byte(a.ex.tip as i8));
        c.insert("enchantFlame", Value::Byte(a.ex.flame as i8));
        c.insert("karoLooting", Value::Short(a.ex.looting.clamp(0, i16::MAX as i32) as i16));
        c.insert("enchantInfinity", Value::Byte((a.ex.pickup.is_none() && !a.ex.creative && a.ex.owner_key != 0) as i8));
        c.insert("enchantPower", Value::Byte(a.shooter.map(|s| s.2).unwrap_or(0) as i8));
        c.insert("enchantPunch", Value::Byte(a.ex.punch as i8));
        c.insert("mobEffects", Value::List(10, vec![]));
        if let Some(p) = &a.ex.pickup {
            let mut it = crate::game::inventory::stack_to_nbt(p, 0, &shared.tables, &shared.blocks);
            it.0.retain(|(k, _)| k != "Slot");
            c.insert("KaroPickup", Value::Compound(it));
        }
    }
    if a.ex.dispensed {
        c.insert("KaroDispensed", Value::Byte(1));
    }
    c.insert("KaroAge", Value::Int(a.age.min(i32::MAX as u32) as i32));
    c
}

/// 記録から 1 本を出す（チャンクの読み込み）。出したら runtime id。見せるのは見回り（show_arrows）が
pub(super) fn restore(m: &mut Mobs, shared: &Shared, c: &Compound) -> Option<u64> {
    let id = c.str("identifier")?;
    if !is_saved_id(id) {
        return None;
    }
    let fl = |k: &str| -> Option<[f32; 3]> {
        match c.get(k) {
            Some(Value::List(_, l)) if l.len() == 3 => {
                let v: Vec<f32> = l.iter().filter_map(|v| if let Value::Float(f) = v { Some(*f) } else { None }).collect();
                (v.len() == 3).then(|| [v[0], v[1], v[2]])
            }
            _ => None,
        }
    };
    let pos = fl("Pos")?;
    let vel = fl("Motion").unwrap_or([0.0; 3]);
    let stuck_at: Vec<i64> = match c.get("StuckToBlockPos") {
        Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::Int(i) = v { Some(*i as i64) } else { None }).collect(),
        _ => vec![],
    };
    let stuck = stuck_at.len() == 3 && stuck_at.iter().any(|&v| v != 0);
    let creative = c.int("isCreative").unwrap_or(0) != 0;
    let player = c.int("player").unwrap_or(0) != 0;
    let owner_key = c.int("OwnerNew").or_else(|| c.int("OwnerID")).filter(|&k| player && k != -1 && k != 0).unwrap_or(0);
    let dispensed = c.int("KaroDispensed").unwrap_or(0) != 0;
    let mut ex = ArrowEx { creative, owner_key, dispensed, ..Default::default() };
    if stuck {
        ex.stuck_to = Some([0, 1, 2].map(|i| stuck_at[i] as i32));
        ex.stuck_check = c.int("KaroStuck").unwrap_or(0) == 0;
        ex.settle = Some(crate::game::redstone::steps());
    }
    if let Some(Value::List(_, r)) = c.get("Rotation") {
        if let [Value::Float(y), Value::Float(p)] = r.as_slice() {
            ex.rot = Some([*p, *y]);
        }
    }
    if id == "minecraft:thrown_trident" {
        let (_, item) = crate::game::inventory::stack_from_nbt(c.compound("Trident")?, &shared.tables)?;
        let slot = c.int("favoredSlot").filter(|&s| (0..9).contains(&s)).unwrap_or(-1);
        // favoredSlot が無い（BDS は -1 のことがある）ときは、空いている所へ（give_back は slot が埋まっていれば空きへ）
        let slot = if slot < 0 { 255 } else { slot as u8 };
        ex.trident = Some(Trident { loyalty: if dispensed { 0 } else { enchant::level(&item, 31) }, channeling: enchant::level(&item, 32) > 0, impaling: enchant::level(&item, 29), slot, item });
        // 外れて落ち始める前の 1 tick に保存した物: 同じだけ待ってから落ちる（そのまま動かすと、2 tick だけ開くトラップドアから抜ける）
        if !stuck && vel == [0.0; 3] {
            ex.tumble = ex.rot.is_some();
            ex.loose_at = Some(crate::game::redstone::steps());
        }
    } else {
        ex.tip = c.int("auxValue").unwrap_or(0).max(0) as u32;
        ex.flame = c.int("enchantFlame").unwrap_or(0) != 0;
        ex.looting = c.int("karoLooting").unwrap_or(0) as i32;
        ex.punch = c.int("enchantPunch").unwrap_or(0) as i32;
        // 拾える矢: プレイヤーが撃った・クリエイティブでない・無限でない（BDS の player_arrow）。ディスペンサーの矢も拾える
        if (player || dispensed) && !creative && c.int("enchantInfinity").unwrap_or(0) == 0 {
            ex.pickup = match c.compound("KaroPickup").and_then(|p| crate::game::inventory::stack_from_nbt(p, &shared.tables)) {
                Some((_, s)) => Some(s),
                None => shared.tables.by_name("minecraft:arrow").map(|i| Stack { id: i.id, meta: ex.tip, count: 1, block_rid: 0, nbt: None, stack_id: 0 }),
            };
        }
        if !player && !creative && ex.pickup.is_none() {
            // モブの矢は残さない（KDS は 5 秒で消す）
            return None;
        }
    }
    let rid = shared.next_entity_id();
    let age = c.int("KaroAge").unwrap_or(0).clamp(0, u32::MAX as i64) as u32;
    let dim = crate::game::dim::current();
    let a = Arrow {
        rid,
        pos,
        vel: if stuck { [0.0; 3] } else { vel },
        owner: 0,
        owner_name: if dispensed { "dispenser".into() } else if player { "player".into() } else { "arrow".into() },
        age,
        stuck,
        viewers: HashSet::new(),
        // 撃った人のつなぎはまだ分からない（持ち主が入っていれば owner_conn が owner_key で探す）
        shooter: None,
        ex,
        dim,
    };
    if let Some(Value::List(_, tags)) = c.get("Tags") {
        let tags: Vec<String> = tags.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect();
        if !tags.is_empty() {
            shared.ws.entity_tags.lock().unwrap().insert(rid, tags);
        }
    }
    m.arrows.insert(rid, a);
    Some(rid)
}

/// 持ち主の今のつなぎ（入り直した・再起動のあとは owner_key で探し直して shooter を付け替える）
fn owner_conn(a: &mut Arrow, sessions: &HashMap<ConnId, Session>) -> Option<ConnId> {
    if let Some((sh, _, _)) = a.shooter {
        if sessions.get(&sh).is_some_and(|s| s.state == State::InGame) {
            return Some(sh);
        }
    }
    if a.ex.owner_key == 0 {
        return None;
    }
    let (&id, s) = sessions.iter().find(|(_, s)| s.state == State::InGame && super::tame::owner_key(s) == a.ex.owner_key)?;
    let (crit, power) = a.shooter.map(|x| (x.1, x.2)).unwrap_or((false, 0));
    a.shooter = Some((id, crit, power));
    a.owner = s.runtime_id;
    a.owner_name = s.identity.display_name.clone();
    Some(id)
}

/// 見せる・隠す（10 tick に 1 回）。前は撃ったときに近くにいた人にしか見せず、あとから来た人・入り直した人には刺さったトライデントが見えなかった
pub(super) fn show_arrows(m: &mut Mobs, players: &[PlayerView], sessions: &HashMap<ConnId, Session>, now: u64, out: &mut Outbox) {
    for a in m.arrows.values_mut() {
        if (now + a.rid) % 10 != 0 {
            continue;
        }
        for p in players {
            let dx = p.feet[0] - a.pos[0];
            let dz = p.feet[2] - a.pos[2];
            let see = p.dim == a.dim && dx * dx + dz * dz <= p.view_blocks * p.view_blocks;
            if see && !a.viewers.contains(&p.id) {
                a.viewers.insert(p.id);
                out.push(p.id, arrow_add(a));
            } else if !see && a.viewers.remove(&p.id) {
                out.push(p.id, pk::remove_actor(a.rid as i64));
            }
        }
        a.viewers.retain(|v| sessions.get(v).is_some_and(|s| s.state == State::InGame));
    }
}

const SHK_DIRS: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

/// シュルカーの弾の向きを選ぶ（Java の ShulkerBullet.selectNextMoveDirection）。axis = 選ばない軸（0 x・1 y・2 z）。
/// feet は追う相手の位置で、人なら目の高さ（足元 + 1.62）を渡す（BDS 1.26.70.3 12/24 bp/KaroAim1 の 20 発の道すじ。前は足元で、
/// 人の頭ではなく腰のあたりへ寄っていた）
fn shulker_pick(a: &mut Arrow, terrain: &mut Terrain, shared: &Shared, feet: [f32; 3], axis: Option<u8>, rng: &mut Rng) {
    let tb = [feet[0].floor() as i32, (feet[1] + 0.9).floor() as i32, feet[2].floor() as i32];
    let mut goal = [tb[0] as f32 + 0.5, tb[1] as f32 + 0.9, tb[2] as f32 + 0.5];
    let c = [tb[0] as f32 + 0.5, tb[1] as f32 + 0.5, tb[2] as f32 + 0.5];
    let near = (0..3).map(|i| (a.pos[i] - c[i]).powi(2)).sum::<f32>() < 4.0;
    let mut dir = None;
    if !near {
        let b = [a.pos[0].floor() as i32, a.pos[1].floor() as i32, a.pos[2].floor() as i32];
        let empty = |t: &mut Terrain, d: usize| {
            let o = SHK_DIRS[d];
            t.block(shared, [b[0] + o[0], b[1] + o[1], b[2] + o[2]]) == shared.air
        };
        let mut list = vec![];
        // x（西 4・東 5）・y（下 0・上 1）・z（北 2・南 3）の順
        for (ax, i, lo, hi) in [(0u8, 0usize, 4usize, 5usize), (1, 1, 0, 1), (2, 2, 2, 3)] {
            if axis == Some(ax) {
                continue;
            }
            if b[i] < tb[i] && empty(terrain, hi) {
                list.push(hi);
            } else if b[i] > tb[i] && empty(terrain, lo) {
                list.push(lo);
            }
        }
        let mut d = rng.below(6) as usize;
        if list.is_empty() {
            let mut n = 5;
            while !empty(terrain, d) && n > 0 {
                d = rng.below(6) as usize;
                n -= 1;
            }
        } else {
            d = list[rng.below(list.len() as i32) as usize];
        }
        let o = SHK_DIRS[d];
        goal = [a.pos[0] + o[0] as f32, a.pos[1] + o[1] as f32, a.pos[2] + o[2] as f32];
        dir = Some(d as u8);
    }
    a.ex.shk_dir = dir;
    let v = [goal[0] - a.pos[0], goal[1] - a.pos[1], goal[2] - a.pos[2]];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    a.ex.shk_delta = if l == 0.0 { [0.0; 3] } else { v.map(|x| x / l * 0.15) };
    a.ex.shk_steps = 10 + rng.below(5) * 10;
}

/// 毎 tick: 目当ての速さへ 0.2 ずつ寄せる（目当ては 1.025 倍ずつ速くなる）・向きを選び直す（Java の ShulkerBullet.tick）
pub(super) fn shulker_steer(a: &mut Arrow, terrain: &mut Terrain, shared: &Shared, feet: [f32; 3], rng: &mut Rng) {
    // 出た tick は選ぶだけ
    let first = a.age <= 1 && a.ex.shk_steps == 0;
    if first {
        shulker_pick(a, terrain, shared, feet, None, rng);
    }
    if !first && a.ex.shk_steps > 0 {
        a.ex.shk_steps -= 1;
        if a.ex.shk_steps == 0 {
            let ax = a.ex.shk_dir.map(|d| [1u8, 1, 2, 2, 0, 0][d as usize]);
            shulker_pick(a, terrain, shared, feet, ax, rng);
        }
    }
    if let Some(d) = a.ex.shk_dir.filter(|_| !first) {
        let ax = [1usize, 1, 2, 2, 0, 0][d as usize];
        let b = [a.pos[0].floor() as i32, a.pos[1].floor() as i32, a.pos[2].floor() as i32];
        let o = SHK_DIRS[d as usize];
        let ahead = [b[0] + o[0], b[1] + o[1], b[2] + o[2]];
        let tb = [feet[0].floor() as i32, feet[1].floor() as i32, feet[2].floor() as i32];
        // 進む先か、その 1 つ下が固ければ選び直す（床のすぐ上を横に飛ぶと、1 tick で上へ向きを変える。BDS 1.26.70.3 12/24）
        let solid = !terrain.boxes(shared, ahead).is_empty() || !terrain.boxes(shared, [ahead[0], ahead[1] - 1, ahead[2]]).is_empty();
        if solid || b[ax] == tb[ax] {
            shulker_pick(a, terrain, shared, feet, Some(ax as u8), rng);
        }
    }
    for i in 0..3 {
        a.ex.shk_delta[i] = (a.ex.shk_delta[i] * 1.025).clamp(-1.0, 1.0);
        a.vel[i] += (a.ex.shk_delta[i] - a.vel[i]) * 0.2;
    }
}

#[cfg(test)]
mod flag_tests {
    use super::*;

    fn arrow(fireball: u8, crit: bool) -> Arrow {
        let ex = ArrowEx { fireball, ..Default::default() };
        Arrow { rid: 1, pos: [0.0; 3], vel: [0.0, 0.0, 1.0], owner: 0, owner_name: String::new(), age: 0, stuck: false, viewers: HashSet::new(), shooter: Some((1, crit, 0)), ex, dim: 0 }
    }

    /// BDS 1.26.70.3 の、出た tick・次の tick・刺さったあとの印（arrow_flags の説明）
    #[test]
    fn flags_like_bds() {
        let bits = |l: &[u32]| l.iter().fold(0i64, |f, b| f | (1i64 << b));
        let mut a = arrow(0, false);
        assert_eq!(arrow_flags(&a), bits(&[5, 48, 49]));
        a.age = 1;
        assert_eq!(arrow_flags(&a), bits(&[14, 34, 48, 49]));
        a.stuck = true;
        assert_eq!(arrow_flags(&a), bits(&[14, 48, 49]));
        a.age = 0; // 刺さると数え直す
        assert_eq!(arrow_flags(&a), bits(&[14, 48, 49]));
        // 会心の粒は、飛んでいる間だけ
        let mut a = arrow(0, true);
        a.age = 2;
        assert_eq!(arrow_flags(&a), bits(&[13, 14, 34, 48, 49]));
        a.age = 0;
        assert_eq!(arrow_flags(&a), bits(&[5, 13, 48, 49]));
        a.age = 1;
        a.stuck = true;
        assert_eq!(arrow_flags(&a), bits(&[14, 48, 49]));
        // 火の玉・シュルカーの弾
        for (k, want) in [(1, vec![0, 14, 34, 48, 49]), (2, vec![0, 14, 34, 48, 49]), (4, vec![14, 34, 49]), (5, vec![14, 34, 48, 49])] {
            let mut a = arrow(k, false);
            a.age = 1;
            assert_eq!(arrow_flags(&a), bits(&want), "{k}");
        }
    }
}
