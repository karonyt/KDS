//! 動きの検査（BDS の server-authoritative-movement に当たるもの）。
//!
//! 統合版はクライアントが自分の位置を PlayerAuthInput で送ってくる。サーバーは前の位置・速さ・足もとの
//! ブロック・効果から「次の tick に出せる速さの上限」と「落ち方（重力 0.08・空気抵抗 0.98）」を同じ式で
//! 計算し、送られた位置と比べる（上限の側で計算するので、正当な動きはいつも内側に入る）。
//! 外れた量を BDS の考え方で貯める:
//!   1 tick の外れ → ずれ（drift。毎 tick 0.9 倍で薄れる）に足す。
//!   ずれが player-movement-distance-threshold を越えたまま player-movement-duration-threshold-in-ms 続いたら
//!   点（score）を 1 足す。player-movement-score-threshold に届いたら、ずれる前の位置へ戻す（MovePlayer reset）。
//! 飛ぶ（落ちない・浮く・上がり続ける）は重力の予測より上にいる tick を数え、続いたら最後に立っていた所へ戻す。
//! 壁抜けは、足もとの小さな箱が丸ごとのブロックに入って 2 tick 続いたら、入る前の位置へ戻す。
//! 瞬間移動（1 tick に 10 ブロック以上）はその場で戻す。
//! 正当な場合は数えない: クリエイティブ・スペクテイター・乗り物・エリトラ・激流・浮遊・死んでいる・寝ている・
//! 次元の移動中・サーバーが動かした直後（テレポート・リスポーン・押し戻し。受け取るまで待つ）・
//! サーバーが送った動き（ノックバック・爆発・風の弾・トライデントなど SetActorMotion）・水/溶岩/泡の柱・
//! はしご/つた/足場・クモの巣/粉雪/ハチミツ・スライム/ベッドで跳ねる・氷・ソウルスピード・速さ/跳躍の効果。

use super::blockcls as bc;
use super::{cfg, flag, Mode};
use crate::game::effects;
use crate::game::session::{Session, Shared};
use crate::proto::packets::input;
use std::collections::HashMap;
use std::sync::Mutex;

const EYE: f32 = 1.62;
/// 戻す先がこれより遠ければ、ひとつ前に受け入れた位置へ戻す（ブロック）
const FAR_BACK: f32 = 6.0;
const HALF_W: f32 = 0.3;

#[derive(Default)]
pub struct MoveState {
    started: bool,
    /// 前の入力のあとのサーバーの位置（違っていたら、サーバーが動かした）
    server_seen: Option<[f32; 3]>,
    /// サーバーが動かした先と、その tick・最後に送り直した tick（受け取るまで待つ）
    await_tp: Option<([f32; 3], u64, u64)>,
    /// Session::teleport（MovePlayer を送る移動）で動いた。次の入力で await_tp の決まりを arrive のほうにする
    pub tp_sent: bool,
    /// 待っているのは MovePlayer を送った移動か（ピストンの押し・place_quiet は前のまま 3 ブロック以内で受け取る）
    tp_strict: bool,
    /// 待っている間にクライアントが送ってきた、ひとつ前の位置（まだ移る前の所。arrived）
    stale: Option<[f32; 3]>,
    /// 待っている間に送った移動の数・クライアントが「移動を当てた」と返した数（HandledTeleport）
    tp_n: (u32, u32),
    /// 最後に受け入れた位置（目の高さ）・クライアントの tick
    last: [f32; 3],
    last_ctick: u64,
    /// 前の tick の水平の速さ（受け入れた分）
    vh: f32,
    /// 次の tick の縦の速さの予測（空中）
    sim_vy: f32,
    on_ground: bool,
    /// 最後に地面にいた位置（飛ぶのを戻す先）
    ground_pos: [f32; 3],
    /// ずれが小さかった最後の位置（速すぎるのを戻す先）
    good_pos: [f32; 3],
    drift: f32,
    out_since: Option<u64>,
    score: f32,
    /// 重力より上にいた tick の数
    hover: u32,
    /// スクリプトが取り消して送り直したブロック（位置・tick）。予測で開いた/消えた間に通り抜けさせない
    guards: Vec<([i32; 3], u64)>,
    /// 受け入れた位置の跡（サーバーの tick・位置）。取り消しを知る前に同じ束で届いた動きを、あとから見るため
    trail: std::collections::VecDeque<(u64, [f32; 3])>,
    /// 壁に入った（入る前の位置・tick）
    phase_pending: Option<([f32; 3], u64)>,
    /// サーバーが送った動き（水平・縦・いつまで）
    imp_h: f32,
    imp_v: f32,
    imp_until: u64,
    /// 横へ飛ばされた（ノックバックなど）。この tick までは、ピストンの通知に歩いた分の見積もりを使わない
    flung_until: u64,
    /// 跳ねる（スライム・ベッド）で上がれる速さ
    bounce_v: f32,
    /// 例外（エリトラなど）が終わってからの猶予（この tick まで縦は見ない）
    grace_until: u64,
    /// 外れの理由（ログ用。いちばん大きいもの）
    why: &'static str,
    why_val: f32,
    /// 続きから入った（Session::resume）人が、サーバーの位置へ来たと分かるまで待つ（最後に MovePlayer を送り直した tick・来たと見る距離）。
    /// 待っている間はクライアントの位置を受け入れない（チート対策の設定に関係なく）。12/19 #1601
    resume_wait: Option<(u64, f32)>,
}

/// サーバーがプレイヤーへ送った動き（SetActorMotion）。pk::set_actor_motion から呼ばれる
static MOTION: Mutex<Option<HashMap<u64, ([f32; 3], std::time::Instant)>>> = Mutex::new(None);

pub fn note_motion(rid: u64, v: [f32; 3]) {
    let mut g = MOTION.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let now = std::time::Instant::now();
    if m.len() > 4096 {
        m.retain(|_, x| now.duration_since(x.1).as_secs() < 5);
    }
    let e = m.entry(rid).or_insert(([0.0; 3], now));
    // 同じ tick に何度も来たら大きいほう
    let mag = |v: [f32; 3]| v[0].abs() + v[1].abs() + v[2].abs();
    if now.duration_since(e.1).as_millis() > 100 || mag(v) > mag(e.0) {
        *e = (v, now);
    }
}

fn take_motion(rid: u64) -> Option<[f32; 3]> {
    let mut g = MOTION.lock().unwrap();
    let m = g.as_mut()?;
    let (v, at) = m.remove(&rid)?;
    (at.elapsed().as_secs() < 3).then_some(v)
}

/// 乗れる・立てるエンティティ（ボート・トロッコ・シュルカーなど）の箱。毎 tick live.rs が入れ替える
pub static SOLID_ENTS: std::sync::RwLock<Vec<(i32, [f32; 3], f32, f32)>> = std::sync::RwLock::new(Vec::new());

/// まわりのブロック（1 回の read_box で読む）
struct Env<'a> {
    min: [i32; 3],
    size: [usize; 3],
    rids: Vec<u32>,
    dim: i32,
    /// 柵などの腕を出すときに使う（単体試験では None＝腕なし）
    sh: Option<&'a Shared>,
}

impl<'a> Env<'a> {
    fn read(shared: &'a Shared, dim: i32, a: [f32; 3], b: [f32; 3]) -> Option<Self> {
        let w = shared.world()?;
        let lo = [a[0].min(b[0]) - 1.0, a[1].min(b[1]) - EYE - 1.7, a[2].min(b[2]) - 1.0];
        let hi = [a[0].max(b[0]) + 1.0, a[1].max(b[1]) + 0.6, a[2].max(b[2]) + 1.0];
        // 遠すぎる（瞬間移動）なら読まない
        if hi[0] - lo[0] > 24.0 || hi[1] - lo[1] > 24.0 || hi[2] - lo[2] > 24.0 {
            return None;
        }
        let min = [lo[0].floor() as i32, lo[1].floor() as i32, lo[2].floor() as i32];
        let max = [hi[0].floor() as i32, hi[1].floor() as i32, hi[2].floor() as i32];
        let rids = w.read_box(min, max, &shared.blocks, shared.air, shared.fallback_block);
        let size = [(max[0] - min[0] + 1) as usize, (max[1] - min[1] + 1) as usize, (max[2] - min[2] + 1) as usize];
        Some(Env { min, size, rids, dim, sh: Some(shared) })
    }

    /// 柵・板ガラス・鉄格子の、隣とつながる腕（表の箱は柱だけ）。隣が読んだ範囲の外ならワールドから引く
    fn arms(&self, p: [i32; 3], rid: u32) -> Vec<[f32; 6]> {
        use crate::game::mobs::physics::{arms_with, conn_of};
        let Some(sh) = self.sh.filter(|_| bc::get(rid) & bc::CONN != 0) else { return vec![] };
        let mut get = |q: [i32; 3]| self.rid(q).or_else(|| sh.world()?.block_at(q, &sh.blocks, sh.air, sh.fallback_block)).unwrap_or(sh.air);
        arms_with(sh, &mut get, p, conn_of(sh, rid))
    }

    fn rid(&self, b: [i32; 3]) -> Option<u32> {
        let d = [b[0] - self.min[0], b[1] - self.min[1], b[2] - self.min[2]];
        if d.iter().any(|&v| v < 0) || d[0] as usize >= self.size[0] || d[1] as usize >= self.size[1] || d[2] as usize >= self.size[2] {
            return None;
        }
        self.rids.get(((d[0] as usize) * self.size[2] + d[2] as usize) * self.size[1] + d[1] as usize).copied()
    }

    fn cls(&self, b: [i32; 3]) -> u16 {
        self.rid(b).map(bc::get).unwrap_or(0)
    }

    /// 箱（min, max）と重なるブロックのどれかが mask を持つか
    fn touches(&self, min: [f32; 3], max: [f32; 3], mask: u16) -> bool {
        for x in min[0].floor() as i32..=max[0].floor() as i32 {
            for y in min[1].floor() as i32..=max[1].floor() as i32 {
                for z in min[2].floor() as i32..=max[2].floor() as i32 {
                    if self.cls([x, y, z]) & mask != 0 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// 体の箱（目の位置から）を e だけ広げたものが mask に触れるか
    fn body_touches(&self, eye: [f32; 3], e: f32, down: f32, mask: u16) -> bool {
        let feet = eye[1] - EYE;
        self.touches([eye[0] - HALF_W - e, feet - down, eye[2] - HALF_W - e], [eye[0] + HALF_W + e, feet + 1.8, eye[2] + HALF_W + e], mask)
    }

    /// 体（目の位置から・高さ h）がブロックの箱に重なるか。読んでいない所は重なると見る。
    /// ピストンで動いている途中の物は、いま体を押している物なので数えない（箱は行き先のマスに丸ごとある）
    fn body_hits(&self, eye: [f32; 3], h: f32) -> bool {
        let lo = [eye[0] - HALF_W + 1e-3, eye[1] - EYE + 1e-3, eye[2] - HALF_W + 1e-3];
        let hi = [eye[0] + HALF_W - 1e-3, eye[1] - EYE + h - 1e-3, eye[2] + HALF_W - 1e-3];
        let c = |v: f32| v.floor() as i32;
        // 柵など 1 より高い箱があるので、1 つ下のマスから
        (c(lo[0])..=c(hi[0])).any(|x| {
            (c(lo[2])..=c(hi[2])).any(|z| {
                (c(lo[1]) - 1..=c(hi[1])).any(|y| {
                    let Some(rid) = self.rid([x, y, z]) else { return true };
                    if bc::get(rid) & bc::MOVING != 0 {
                        return false;
                    }
                    let o = [x as f32, y as f32, z as f32];
                    match bc::info(rid) {
                        Some(i) => i.boxes.iter().chain(&self.arms([x, y, z], rid)).any(|b| (0..3).all(|k| lo[k] < o[k] + b[k + 3] && hi[k] > o[k] + b[k])),
                        // 知らないブロックは丸ごと
                        None => (0..3).all(|k| lo[k] < o[k] + 1.0 && hi[k] > o[k]),
                    }
                })
            })
        })
    }

    /// ピストンで動いている途中の物に載っている（足がそのマスの中か、すぐ上）
    fn on_moving(&self, eye: [f32; 3]) -> bool {
        let feet = eye[1] - EYE;
        let c = |v: f32| v.floor() as i32;
        (c(eye[0] - HALF_W + 1e-3)..=c(eye[0] + HALF_W - 1e-3)).any(|x| {
            (c(eye[2] - HALF_W + 1e-3)..=c(eye[2] + HALF_W - 1e-3)).any(|z| (c(feet - 0.1)..=c(feet + 0.01)).any(|y| self.cls([x, y, z]) & bc::MOVING != 0))
        })
    }

    /// 足もとに立てる物がある（ブロックの箱の上面か、乗れるエンティティ）
    fn on_ground(&self, eye: [f32; 3]) -> bool {
        let feet = eye[1] - EYE;
        // 奈落の床（クライアントにだけある見えない岩盤）。宙に浮いていると見ると、20 tick で落ちる前の所へ戻してしまい、奈落で死なない
        if (feet - crate::world::terrain_gen::void_floor(self.dim)).abs() <= 0.1 {
            return true;
        }
        let (x0, x1, z0, z1) = (eye[0] - HALF_W - 0.02, eye[0] + HALF_W + 0.02, eye[2] - HALF_W - 0.02, eye[2] + HALF_W + 0.02);
        for x in x0.floor() as i32..=x1.floor() as i32 {
            for z in z0.floor() as i32..=z1.floor() as i32 {
                for y in (feet - 1.6).floor() as i32..=(feet + 0.1).floor() as i32 {
                    let Some(rid) = self.rid([x, y, z]) else { continue };
                    // 足場・粉雪の上の面（箱は無いが立てる）
                    if bc::get(rid) & bc::TOP != 0 && (y as f32 + 1.0 - feet).abs() <= 0.1 {
                        return true;
                    }
                    // シュルカーボックスのふた（開いている間は 0.5 上まで。開け閉めの途中も床とみる）
                    if bc::get(rid) & bc::LID != 0 && feet >= y as f32 + 0.9 && feet <= y as f32 + 1.6 {
                        return true;
                    }
                    let Some(info) = bc::info(rid) else {
                        // 知らないブロックは丸ごと
                        if (y as f32 + 1.0 - feet).abs() <= 0.1 {
                            return true;
                        }
                        continue;
                    };
                    for bx in info.boxes.iter().chain(&self.arms([x, y, z], rid)) {
                        let top = y as f32 + bx[4];
                        if top >= feet - 0.1
                            && top <= feet + 0.1
                            && x as f32 + bx[0] < x1
                            && x as f32 + bx[3] > x0
                            && z as f32 + bx[2] < z1
                            && z as f32 + bx[5] > z0
                        {
                            return true;
                        }
                    }
                }
            }
        }
        // ボート・トロッコなどの上
        if let Ok(l) = SOLID_ENTS.read() {
            for &(d, p, hw, h) in l.iter() {
                if d == self.dim && (p[1] + h - feet).abs() <= 0.25 && (p[0] - eye[0]).abs() < hw + HALF_W + 0.1 && (p[2] - eye[2]).abs() < hw + HALF_W + 0.1 {
                    return true;
                }
            }
        }
        false
    }

    /// 足の下の床の種類（氷・スライム・ソウルサンド）
    fn below(&self, eye: [f32; 3]) -> u16 {
        let feet = eye[1] - EYE;
        let mut c = 0;
        for x in (eye[0] - HALF_W).floor() as i32..=(eye[0] + HALF_W).floor() as i32 {
            for z in (eye[2] - HALF_W).floor() as i32..=(eye[2] + HALF_W).floor() as i32 {
                for y in (feet - 0.7).floor() as i32..=(feet - 0.01).floor() as i32 {
                    c |= self.cls([x, y, z]);
                }
            }
        }
        c
    }

    /// 足もとの小さな箱が丸ごとのブロックの中にあるか（壁抜け）
    fn inside_full(&self, eye: [f32; 3]) -> bool {
        let feet = eye[1] - EYE;
        let (lo, hi) = ([eye[0] - 0.15, feet + 0.2, eye[2] - 0.15], [eye[0] + 0.15, feet + 0.45, eye[2] + 0.15]);
        for x in lo[0].floor() as i32..=hi[0].floor() as i32 {
            for y in lo[1].floor() as i32..=hi[1].floor() as i32 {
                for z in lo[2].floor() as i32..=hi[2].floor() as i32 {
                    let r = self.rid([x, y, z]);
                    if r.is_some_and(|r| bc::get(r) & bc::FULL != 0 && bc::info(r).is_some()) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// テレポートを受け取るのを待つ長さ（tick）。過ぎたら、前の決まり（行き先から 3 ブロック以内）でも受け取る
const ARRIVE_TICKS: u64 = 20;

/// テレポートの行き先 target へ、クライアントが本当に着いたか。stale = ひとつ前に送ってきた位置（まだ移る前の所）。
/// MovePlayer が届くまでクライアントは元の所のまま入力を送り続ける。前は行き先から 3 ブロック以内なら着いたと見ていたので、
/// 3 ブロックより近い移動では元の所をそのまま受け入れ、スクリプトの player.location が元の所に戻っていた。
/// 「線を越えたら 1 ブロック戻す」パックは戻るまで毎 tick 送り直し、その数だけ人が引き戻された。
/// BDS 1.26.70.3（12/23 パック KaroB2tp・遅れ 0.3 秒のクライアント）: 送った tick から location は行き先のままで、元の所へは一度も戻らない
///
/// handled = 送った移動を全部当てたと返してきた（PlayerAuthInput の HandledTeleport を数えた）。返してこないクライアントは動きで見る
fn arrived(target: [f32; 3], client: [f32; 3], stale: Option<[f32; 3]>, handled: bool) -> bool {
    let d = super::dist3(client, target);
    // 着いた入力は、元の所から行き先のそばへ 1 tick で跳ぶ（ひとつ前の位置より行き先に近い）
    d <= 0.05 || d <= 2.5 && (handled || stale.is_some_and(|p| d + 0.01 < super::dist3(client, p)))
}

fn hdist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl MoveState {
    fn reset_at(&mut self, p: [f32; 3], tick: u64) {
        let vh = if self.started { hdist(p, self.last) } else { 0.0 };
        self.vh = vh.min(4.0);
        self.last = p;
        self.good_pos = p;
        self.ground_pos = p;
        self.drift = 0.0;
        self.out_since = None;
        self.score = 0.0;
        self.hover = 0;
        self.phase_pending = None;
        self.trail.clear();
        self.sim_vy = 0.0;
        self.grace_until = tick + 20;
        self.started = true;
    }
}

impl MoveState {
    /// ピストンが動かすブロックに押された（redstone::shove）。押された分を「サーバーが送った動き」と同じに扱い、
    /// 上がりすぎ・速すぎ・浮くとして数えない。#1581 Earth -7295,66,3755 のスライムとピストンの昇降機
    /// （磨かれた玄武岩の床で 40 ブロックほど上がる）: 押し上げられるたびに縦 0.5〜1.0 を「飛ぶ(上昇)」に数え、
    /// 貯まると下の受け入れた位置へ戻していた（乗っている人には床をすり抜けて落ちたように見える）
    fn note_push(&mut self, ax: usize, dv: f32, tick: u64) {
        if ax == 1 {
            if dv > 0.0 {
                self.imp_v = self.imp_v.max(dv * 1.3 + 0.2);
            }
        } else {
            self.imp_h = self.imp_h.max(dv.abs() * 1.3 + 0.3);
        }
        // 昇降機は 1 回押すと次まで 2〜4 tick。続けて押される間は切れないように少し長めに
        self.imp_until = self.imp_until.max(tick + 20);
        self.hover = 0;
    }
}

/// 押した先への直しをどうするか（shove_step）
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShoveStep {
    /// 押した先に着いた・あきらめた: クライアントの位置を使う
    Done,
    /// 送らずに待つ（サーバーでは押した先にいる）
    Wait,
    /// 直しを送る
    Fix,
    /// 直しを 1 回だけ送って終わる
    FixOnce,
}

/// 直しと直しの間（tick）
const SHOVE_FIX_EVERY: u64 = 6;
/// 押したあと、クライアントが自分で押されて来るのを待つ tick
const SHOVE_GRACE: u64 = 1;
/// 小さいずれを直すまでの tick
const SHOVE_SMALL_TICKS: u64 = 10;

/// ピストンに押された人の位置の直し。off = 押した向きに測った、クライアントの位置 − 押した先。t0 = 押した tick・last = 前に送った tick。
/// BDS 1.26.70.3 で測った（12/23 #1628。自分で押される客・押されない客・直しにも従わない客、往復の遅れ 0〜0.3 秒）:
/// - 0.8・1.0 ずれている間: すぐ 1 回、そのあと 6 tick に 1 回（従わない客で 1・7・13・19…）。遅れ 0 の自分で押される客には 1 回も送らない
/// - 0.2 のずれ（先の壁で止まった）: 10 tick 続いたら 1 回だけ
/// 境目は player-position-acceptance-threshold の既定の 0.5 にした（0.2 と 0.8 の間は測っていない）。クライアントが押される途中の
/// 半分（0.5）は送らない側に入れる。
/// 前は入力のたびに送っていた（昇降機 25 段で遅れ 0.1 秒なら 87 回。BDS は 20 段で 20 回）
pub fn shove_step(off: f32, tick: u64, t0: u64, last: u64) -> ShoveStep {
    let age = tick.saturating_sub(t0);
    if off >= -0.02 || age > 40 {
        ShoveStep::Done
    } else if off >= -0.51 {
        if age >= SHOVE_SMALL_TICKS { ShoveStep::FixOnce } else { ShoveStep::Wait }
    } else if age >= SHOVE_GRACE && (last == 0 || tick >= last + SHOVE_FIX_EVERY) {
        ShoveStep::Fix
    } else {
        ShoveStep::Wait
    }
}

/// 床が上へ引き上げられた（粘着ピストンが縮んで引いた）とき、その場で直しを送るか。off は shove_step と同じ。
/// BDS 1.26.70.3 で測った（12/23 #1628。飛行機械に床と天井を付けたかご・往復の遅れ 0〜0.2 秒）: 引き上げは、床が上がり切る tick
/// （State=3 の次）に、クライアントの最後の位置がまだ下なら送る（自分では動かない客・遅れのある客は、ほぼ毎回 1 tick）。
/// 自分で半分（0.5）まで上がって来ている客には送らない（遅れ 0 で自分で押される客）。押し上げにはこの早い直しが無い
fn pull_fix_now(off: f32) -> bool {
    off < -0.51
}

/// 上へ引き上げた床が上がり切ったとき（redstone::shove）: 追い越された人へ、次の入力を待たずに直しを送る
pub fn pulled_up(s: &mut Session, shared: &Shared) {
    // テレポートの着く前は、クライアントの位置が前の場所のまま
    if s.ac.mv.await_tp.is_some() || !pull_fix_now(s.client_pos[1] - s.position[1]) {
        return;
    }
    send_fix(s, shared, s.position, 1, s.client_tick);
}

/// ピストンに押された人の、この入力の位置（on_input へ渡す）。c = 客の申告・ctick = 入力の tick。
/// 客がまだ押される前の位置から来る間は、押した先にいるものとして扱い、BDS と同じ間合いで CorrectPlayerMovePrediction を送る（shove_step）。
/// 前はクライアントの位置を受け入れて、押されないことがあった（12/14）
pub fn shoved_input(s: &mut Session, shared: &Shared, c: [f32; 3], ctick: u64) -> [f32; 3] {
    let mut at = c;
    if let Some((ax, sg, tgt, t0)) = s.shoved {
        at[ax] = tgt;
        let lost = s.dead || s.body.riding.is_some() || s.dim_changing.is_some()
            // 上へ押された人が、もう床の無い所へ歩いて出た（落ちているのを引き上げない）。入力のとおりに歩いた体がまだ床の上なら、
            // 遅れでずれた自分の画面で落ちているだけなので、床の上へ直す（pushline.rs）
            || ax == 1 && sg > 0.0 && s.tick >= t0 + 4 && s.push_line.stands_at().is_none() && !supported(shared, s.dim, at);
        let step = if lost { ShoveStep::Done } else { shove_step((c[ax] - tgt) * sg, s.tick, t0, s.shove_fix) };
        if matches!(step, ShoveStep::Fix | ShoveStep::FixOnce) {
            send_fix(s, shared, at, ax, ctick);
        }
        if matches!(step, ShoveStep::Done | ShoveStep::FixOnce) {
            s.shoved = None;
        }
        if step == ShoveStep::Done {
            at = c;
        } else {
            // サーバーが置くのは押した軸だけ。ほかの軸は客の動きなので、on_input でいつもどおり確かめる
            s.position[ax] = tgt;
        }
    }
    if s.shoved.is_none() {
        stray_fix(s, shared, c, ctick);
    }
    // 自分の画面だけで落ちていた人が、直しで床の上へ戻った。サーバーの体は床に立ったままなので、落ちた距離を数え直す
    // （BDS 1.26.70.3 12/24・KaroEh1: 自分の画面で 3.4〜7.6 落ちてから戻された 3 人とも、落下の傷は無い）。戻らずに落ちた人の距離は残る
    if s.push_line.stands_at().is_some() && !s.push_line.strayed(at) && at[1] > s.position[1] + 0.5 {
        s.reset_fall();
    }
    at
}

/// 押した高さに着いたあとも、押した床に立っているはずの客が離れたままなら、床の上へ直す（c = 客の申告）。
/// BDS 1.26.70.3 で測った（12/24 #1628。遅れ 0.1・0.3 秒で昇降機の上を走る客）: 押し終わったあとも、離れている間は 6 tick ごとに直しが来る。
/// 直さないと、横へずれた自分の画面の床の端から落ちる（18 回で 12。BDS は 3）
pub fn stray_fix(s: &mut Session, shared: &Shared, c: [f32; 3], ctick: u64) {
    let Some(e) = s.push_line.stands_at().filter(|_| s.push_line.strayed(c) && s.tick >= s.shove_fix + SHOVE_FIX_EVERY) else { return };
    let from = [c[0], e[1], c[2]];
    // 線の上に立てないとき（ほかのブロックが来たなど）は送らない
    if super::dist3(line_spot(s, shared, from, 1), e) < 0.01 {
        send_fix(s, shared, from, 1, ctick);
    }
}

/// 直しで送る位置。横の位置は、通知が届くまでの間は線の上（pushline.rs）。体が入り、床のある所だけ
fn line_spot(s: &Session, shared: &Shared, eye: [f32; 3], ax: usize) -> [f32; 3] {
    let Some(v) = s.push_line.at() else { return eye };
    let h = s.body.height();
    let Some(env) = Env::read(shared, s.dim, eye, [v[0], eye[1], v[1]]) else { return eye };
    let q = s.push_line.aim([eye[0], eye[2]], |q| {
        let e = with_xz(eye, q, ax);
        !env.body_hits(e, h) && (ax != 1 || env.on_moving(e) || env.on_ground(e))
    });
    with_xz(eye, q, ax)
}

/// 直し（CorrectPlayerMovePrediction）を送る。eye = サーバーの位置・ax = 押した軸・ctick = 直す入力の tick
pub fn send_fix(s: &mut Session, shared: &Shared, eye: [f32; 3], ax: usize, ctick: u64) {
    let to = line_spot(s, shared, eye, ax);
    let v = s.push_line.speed();
    s.queue(crate::proto::packets_cmd::correct_player_move(shove_eye(to), [v[0], -0.0784, v[1]], s.pitch, s.yaw, true, ctick));
    s.push_line.corrected(s.tick);
    s.shove_fix = s.tick;
}

/// 横の位置を q に替える（押した軸はそのまま）
pub fn with_xz(p: [f32; 3], q: [f32; 2], ax: usize) -> [f32; 3] {
    [if ax == 0 { p[0] } else { q[0] }, p[1], if ax == 2 { p[2] } else { q[1] }]
}

/// 歩く速さの倍率（効果・スクリプトが変えた値。ふつう 1）
fn walk_mult(b: &crate::game::survival::Body) -> f32 {
    let fx = &b.effects;
    let mut m = (1.0 + 0.2 * fx.level(effects::SPEED) as f32) * (1.0 - 0.15 * fx.level(effects::SLOWNESS) as f32).max(0.15);
    // スクリプトが速さの元を変えたとき（setCurrentValue）は、その分だけ速くてよい
    if let Some(b) = fx.move_base {
        m *= (b / 0.1).max(0.0);
    }
    // 値そのものを書いたとき（効果は掛からない）
    if let Some(v) = fx.move_set {
        m = (v / 0.1).max(0.0);
    }
    m
}

/// ピストンの通知に、歩いた分の見積もり（pushline.rs）を使ってよいか。歩き以外で動いている・移動の届くのを待っている間は使わない
pub fn line_ok(s: &Session) -> bool {
    let st = &s.ac.mv;
    let flying = s.body.gliding || s.body.age < s.body.spin_until + 10 || s.tick < st.flung_until;
    let waiting = st.tp_sent || st.tp_strict && st.await_tp.is_some() || st.resume_wait.is_some() || s.dim_changing.is_some();
    !(s.dead || s.body.riding.is_some() || s.block_seat.is_some() || flying || waiting)
}

/// 入力が届いた: 歩いた分の線を進める（位置を決める前に呼ぶ）。c = 客の申告
pub fn line_input(s: &mut Session, shared: &Shared, c: [f32; 3], yaw: f32, mv: [f32; 2], flags: u128) {
    // 数でない・大きすぎる値は使わない（位置はこのあと on_input も断る）
    let bad = c.iter().chain(&mv).chain([&yaw]).any(|v| !v.is_finite() || v.abs() > 3.0e7);
    if bad || !line_ok(s) {
        s.push_line.clear();
    }
    if bad {
        return;
    }
    s.push_line.check(s.position);
    let (sin, cos) = yaw.to_radians().sin_cos();
    let mut wish = [mv[0] * cos - mv[1] * sin, mv[1] * cos + mv[0] * sin];
    let l = wish[0].hypot(wish[1]);
    if l > 1.0 {
        wish = wish.map(|v| v / l);
    }
    let has = |f: u32| flags & (1u128 << f) != 0;
    let mult = walk_mult(&s.body);
    let leap = if has(input::START_JUMPING) && s.body.sprinting { [-sin * 0.2, cos * 0.2] } else { [0.0; 2] };
    // 線がある間だけ、まわりのブロックを読む。高さは押した床の上（床から離れた人はサーバーの位置）
    let (y, h, tick) = (s.push_line.stands_at().map_or(s.position[1], |e| e[1]), s.body.height(), s.tick);
    let at = s.push_line.at().map(|v| [v[0], y, v[1]]);
    let env = at.and_then(|e| Env::read(shared, s.dim, e, e));
    let swims = at.zip(env.as_ref()).is_some_and(|(e, env)| env.body_touches(e, 0.0, 0.0, bc::LIQUID | bc::CLIMB));
    let off = has(input::START_JUMPING) || s.body.flying || swims;
    let m = super::pushline::Step { wish, leap, run: s.body.sprinting, off, ground: has(input::VERTICAL_COLLISION), mult };
    s.push_line.input(c, m, tick, |q| env.as_ref().is_some_and(|e| !e.body_hits([q[0], y, q[1]], h)));
    // 端から歩いて出た
    if s.push_line.stands_at().zip(env.as_ref()).is_some_and(|(e, env)| !env.on_moving(e) && !env.on_ground(e)) {
        s.push_line.no_floor(tick);
    }
}

/// 直しで送る目の位置。BDS 1.26.70.3 は床 + 1.62001 を送る（床 104 で 105.62001）。床 + 1.62 のままだと f32 の丸めで
/// 足が床の面より下になる高さがある（60〜319 のうち 196）ので、いつも床の面より上になるように送る
pub fn shove_eye(mut p: [f32; 3]) -> [f32; 3] {
    p[1] = (p[1] + 1e-5).max(p[1].next_up());
    p
}

/// その目の位置で、足もとに立てる物があるか
pub fn supported(shared: &Shared, dim: i32, eye: [f32; 3]) -> bool {
    Env::read(shared, dim, eye, eye).is_none_or(|e| e.on_ground(eye))
}

/// ピストンに押された（redstone::shove から）。ax は押した向きの軸、dv は動かした量
pub fn note_shove(s: &mut Session, ax: usize, dv: f32) {
    let tick = s.tick;
    s.ac.mv.note_push(ax, dv, tick);
}

/// 入りたてで地形を待っている間（Java の人が PLAYER_LOADED を送るまで）: 縦（上がる・浮く）は見ない。
/// 地形が届く前に落ちて、届いたブロックの上へ押し戻されるのを「飛ぶ(上昇)」にしない（統合版は読み込み画面の間は動かない）
pub fn loading_grace(s: &mut Session) {
    let st = &mut s.ac.mv;
    st.grace_until = st.grace_until.max(s.tick + 20);
    st.hover = 0;
    st.drift = 0.0;
    st.out_since = None;
}

/// from → to の動きがボーダーの壁（world/border.rs）を越えるか。
/// 本物の統合版クライアントは、チャンクに付いた柱の一覧で自分から止まる。ここで止めるのは、それを知らないクライアント:
/// Java 版の人・一覧の無いチャンクを持ったまま本体の入れ替えをまたいだ人・後から置いたボーダー（BDS もチャンクは送り直さない）。
/// サバイバルとアドベンチャーだけ（BDS 1.26.70.3・12/25 par/bp/KaroBord1・2: クリエイティブとスペクテイターは通れる）
fn border_crossed(s: &Session, shared: &Shared, from: [f32; 3], to: [f32; 3]) -> bool {
    matches!(s.game_mode, 0 | 2)
        && shared.world_in(s.dim).is_some_and(|w| crate::world::border::crossed([from[0], from[2]], [to[0], to[2]], |cx, cz| w.border_cols(cx, cz, &shared.blocks, shared.fallback_block)))
}

/// 壁で止めた人を置く所。壁に沿ってすべる・落ちるのはそのまま（BDS も横だけ止まる）。
/// 歩きより速くはすべらせず、上がらせず、途中でブロックに当たるなら元の所（ここで動きの検査を抜けさせない）
fn border_stop(s: &Session, shared: &Shared, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    let Some(w) = shared.world_in(s.dim) else { return from };
    let q = crate::world::border::stop([from[0], from[2]], [to[0], to[2]], |cx, cz| w.border_cols(cx, cz, &shared.blocks, shared.fallback_block));
    let d = [q[0] - from[0], to[1].min(from[1]) - from[1], q[1] - from[2]];
    if d[0].hypot(d[2]) > 0.36 || d[1] < -4.0 {
        return from;
    }
    let at = |t: f32| [from[0] + d[0] * t, from[1] + d[1] * t, from[2] + d[2] * t];
    let p = at(1.0);
    let n = (super::dist3(from, p) / 0.4).ceil().max(1.0) as i32;
    let clear = Env::read(shared, s.dim, from, p).is_some_and(|e| (1..=n).all(|i| !e.body_hits(at(i as f32 / n as f32), 1.8)));
    if clear { p } else { from }
}

/// 取り消したブロックを覚えておく時間（tick）
const GUARD_TICKS: u64 = 40;

/// スクリプトの before が取り消した（playerInteractWithBlock・playerBreakBlock）。クライアントは予測でドアを開け／
/// ブロックを消しているので、UpdateBlock が届くまでの間にそこを通れる。サーバー上の形（閉じたまま・残ったまま）で
/// 当たりを見て、通り抜けた動きは戻す。ドアは上下で 1 つなので上下 1 マスも見る（当たりの無い所は数えない）
pub fn note_cancel(s: &mut Session, shared: &Shared, pos: [i32; 3], with_vertical: bool) {
    let tick = s.tick;
    let g = &mut s.ac.mv.guards;
    g.retain(|(_, t)| tick < t + GUARD_TICKS);
    let mut add = |p: [i32; 3]| {
        if let Some(e) = g.iter_mut().find(|(q, _)| *q == p) {
            e.1 = tick;
        } else if g.len() < 32 {
            g.push((p, tick));
        }
    };
    add(pos);
    if with_vertical {
        add([pos[0], pos[1] + 1, pos[2]]);
        add([pos[0], pos[1] - 1, pos[2]]);
    }
    // 通信が詰まると、触った知らせと通り抜けた動きが同じ tick にまとめて届き、動きのほうを先に受け入れている。直前の跡を見直して戻す
    let Some(c) = super::CFG.get() else { return };
    if !c.cancel_phase.on() || !s.ac.mv.started || s.ac.mv.await_tp.is_some() || matches!(s.game_mode, 1 | 6) || s.dead || s.body.riding.is_some() || s.dim_changing.is_some() {
        return;
    }
    let trail: Vec<[f32; 3]> = s.ac.mv.trail.iter().map(|x| x.1).collect();
    if let Some(from) = trail_crossed(&trail, |a, b| crossed_guard(shared, s.dim, a, b, &s.ac.mv.guards).is_some()) {
        let now = s.position;
        correct(s, c.cancel_phase, from, "取り消した所を通り抜け", format_args!("{pos:?}: {:?} → {:?}（まとめて届いた）", round(from), round(now)));
    }
}

/// 跡のうち、取り消した所を最初に横切る直前の位置
fn trail_crossed(trail: &[[f32; 3]], crossed: impl Fn([f32; 3], [f32; 3]) -> bool) -> Option<[f32; 3]> {
    trail.windows(2).find(|w| crossed(w[0], w[1])).map(|w| w[0])
}

/// 体の箱（目の高さの位置から）が、取り消したブロックのサーバー上の当たり箱に入るか。
/// 横は 0.05・下は 0.1・上は 0.05 縮めて見る（触れる・上に立つ・頭をこするは数えない）
fn body_hits_guard(shared: &Shared, dim: i32, eye: [f32; 3], guards: &[([i32; 3], u64)]) -> Option<[i32; 3]> {
    let w = shared.world_in(dim)?;
    for (b, _) in guards {
        let rid = w.block_at(*b, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let Some(info) = bc::info(rid) else { continue };
        let mut boxes = std::borrow::Cow::Borrowed(&info.boxes);
        if bc::get(rid) & bc::CONN != 0 {
            let mut get = |q: [i32; 3]| w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
            boxes = std::borrow::Cow::Owned(crate::game::mobs::physics::shape_with(shared, &mut get, *b, rid));
        }
        if body_in_boxes(eye, *b, &boxes) {
            return Some(*b);
        }
    }
    None
}

/// 体の箱がブロック b の当たり箱（0〜1 の相対）のどれかに入るか
fn body_in_boxes(eye: [f32; 3], b: [i32; 3], boxes: &[[f32; 6]]) -> bool {
    let feet = eye[1] - EYE;
    let (x0, x1) = (eye[0] - HALF_W + 0.05, eye[0] + HALF_W - 0.05);
    let (z0, z1) = (eye[2] - HALF_W + 0.05, eye[2] + HALF_W - 0.05);
    let (y0, y1) = (feet + 0.1, feet + 1.8 - 0.05);
    boxes.iter().any(|bx| {
        let (bx0, by0, bz0) = (b[0] as f32 + bx[0], b[1] as f32 + bx[1], b[2] as f32 + bx[2]);
        let (bx1, by1, bz1) = (b[0] as f32 + bx[3], b[1] as f32 + bx[4], b[2] as f32 + bx[5]);
        x0 < bx1 && x1 > bx0 && y0 < by1 && y1 > by0 && z0 < bz1 && z1 > bz0
    })
}

/// from → to を 0.1 刻みで見て、途中で箱に入るか（from がもう中なら false）
#[cfg(test)]
fn sweep_hits(from: [f32; 3], to: [f32; 3], b: [i32; 3], boxes: &[[f32; 6]]) -> bool {
    if body_in_boxes(from, b, boxes) {
        return false;
    }
    let len = super::dist3(from, to);
    let n = ((len / 0.1).ceil() as i32).max(1);
    (1..=n).any(|i| {
        let t = i as f32 / n as f32;
        body_in_boxes([from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t], b, boxes)
    })
}

#[cfg(test)]
mod cancel_phase_tests {
    use super::*;
    const B: [i32; 3] = [0, 64, 0];
    // 閉じたドア（北側の板）・閉じた下付き/上付きトラップドア・閉じたフェンスゲート（東西向き）・丸ごと
    const DOOR: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 0.1875]];
    const TD_LOW: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 0.1875, 1.0]];
    const TD_HIGH: [[f32; 6]; 1] = [[0.0, 0.8125, 0.0, 1.0, 1.0, 1.0]];
    const TD_OPEN_SIDE: [[f32; 6]; 1] = [[0.0, 0.0, 0.8125, 1.0, 1.0, 1.0]];
    const GATE: [[f32; 6]; 1] = [[0.0, 0.0, 0.375, 1.0, 1.5, 0.625]];
    const FULL: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
    fn eye(x: f32, feet: f32, z: f32) -> [f32; 3] {
        [x, feet + EYE, z]
    }

    #[test]
    fn walk_through_door_gate_trapdoor_side() {
        // 南（z+）から北へ 1 tick ずつ歩いて、板をまたぐ
        for bx in [&DOOR, &GATE, &TD_OPEN_SIDE] {
            let mut hit = false;
            let mut z = 1.8;
            while z > -0.8 {
                hit |= sweep_hits(eye(0.5, 64.0, z), eye(0.5, 64.0, z - 0.3), B, bx);
                z -= 0.3;
            }
            assert!(hit, "{bx:?}");
        }
    }

    #[test]
    fn fall_through_trapdoor() {
        // 上付き（上の段）・下付き（その段の床）を上から落ちて抜ける
        assert!(sweep_hits(eye(0.5, 65.0, 0.5), eye(0.5, 64.3, 0.5), B, &TD_HIGH));
        assert!(sweep_hits(eye(0.5, 64.3, 0.5), eye(0.5, 63.5, 0.5), B, &TD_LOW));
        // 上がって抜ける（開けて下から上る）
        assert!(sweep_hits(eye(0.5, 62.9, 0.5), eye(0.5, 63.4, 0.5), B, &TD_HIGH));
    }

    #[test]
    fn no_false_positive() {
        // 閉じたトラップドア・ハーフの上に立つ・上を歩く
        assert!(!sweep_hits(eye(0.5, 64.1875, 0.5), eye(0.8, 64.1875, 0.5), B, &TD_LOW));
        assert!(!sweep_hits(eye(0.5, 65.0, 0.5), eye(0.9, 65.0, 0.9), B, &FULL));
        // 上付きトラップドアの下を歩く（頭をこする）
        assert!(!sweep_hits(eye(0.5, 63.0, -0.5), eye(0.5, 63.0, 0.5), B, &TD_HIGH));
        // ドアの手前で止まる・横に沿って歩く（触れるだけ）
        assert!(!sweep_hits(eye(0.5, 64.0, 0.6), eye(0.5, 64.0, 0.49), B, &DOOR));
        assert!(!sweep_hits(eye(-0.3, 64.0, 0.5), eye(1.3, 64.0, 0.5), B, &DOOR));
        // 当たりの無い所（空気）
        assert!(!sweep_hits(eye(0.5, 64.0, 1.5), eye(0.5, 64.0, -0.5), B, &[]));
    }
}

/// 前の位置 → 送られた位置の間に、取り消したブロックの中を通ったか（前の位置がもう中なら見ない: 閉じ込めない）
fn crossed_guard(shared: &Shared, dim: i32, from: [f32; 3], to: [f32; 3], guards: &[([i32; 3], u64)]) -> Option<[i32; 3]> {
    if body_hits_guard(shared, dim, from, guards).is_some() {
        return None;
    }
    let len = super::dist3(from, to);
    if len > 12.0 {
        return None;
    }
    let n = ((len / 0.1).ceil() as i32).max(1);
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let p = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t, from[2] + (to[2] - from[2]) * t];
        if let Some(b) = body_hits_guard(shared, dim, p, guards) {
            return Some(b);
        }
    }
    None
}

/// 続きから入った人（入口の別の本体から移ってきた・二重ログインで前の接続を切って入れ直した・入れ替えで引き継いだ）は、
/// クライアントがサーバーの位置（MovePlayer）へ来たと分かるまで、送られた位置を受け入れない（Session::resume が呼ぶ）。
///
/// 12/19 #1601 ダンジョン1: スマホで Earth に入った同じ人を、入口がすぐダンジョンへ渡した（Earth の StartGame から 1 秒もたたずに）。
/// クライアントは移った先の MovePlayer をすぐには当てず、Earth の位置のまま入力を送ってきた。下の await_tp は「見るだけ」の設定
/// （server-authoritative-movement=server-auth・strict でない＝本番の全台）だと 100 tick（5 秒）で待つのをやめてクライアントの位置を
/// 受け入れるので、ダンジョンのワールドに Earth の高さの人ができ、アドオンの enforceFloorQuotas（高さだけで階を決める）が
/// 「上の階にいる」と見て 1 階の上り階段の下へ移した（そこで倒された）。手元の再現（入口＋本体 2 つ・MovePlayer を 8 秒当てない
/// クライアント）でも、入って 101 tick 目にスクリプトの location.y が前の本体の高さになり、高さで階を決める試験のパックが戻した。
/// BDS 1.26.70.3 は移動のたびに入り直す（StartGame から）ので、入った直後のスクリプトの位置はいつも保存された位置。前のワールドの位置を
/// 受け入れる道はない。続きからの人は、MovePlayer を 1 秒ごとに送り直し、来るまで待つ（あきらめない）
///
/// going = 入れ替えの前から自分で動いていて、MovePlayer を送っていない（Stash::going）。次に届くのは続きの 1 tick なので、
/// 落ちている・滑空している人は、最後の 1 tick に動いた距離まで受け入れる。離れていたら、1 秒後に MovePlayer を送る
pub fn await_resume(s: &mut Session, going: Option<f32>) {
    s.ac.mv.resume_wait = Some((s.tick, going.map_or(2.5, |v| (v + 0.5).max(2.5))));
}

/// クライアントがサーバーの位置にいて、自分で動いているとき（送った移動を待っていない・サーバーが動かしていない）、最後の 1 tick に動いた距離
pub fn going(s: &Session) -> Option<f32> {
    let m = &s.ac.mv;
    let own = m.started && !m.tp_sent && m.await_tp.is_none() && m.resume_wait.is_none() && m.server_seen.is_some_and(|p| super::dist3(p, s.position) <= 0.01);
    let mut t = m.trail.iter().rev();
    own.then(|| t.next().zip(t.next()).map_or(0.0, |(a, b)| super::dist3(a.1, b.1)))
}

/// 戻す・動かす位置をクライアントへ最後に送った tick（受け取るのを待っている間だけ）。Java 版の人へ送り直すかを見る（java/play.rs）
pub fn asked_at(s: &Session) -> Option<u64> {
    s.ac.mv.await_tp.map(|w| w.2)
}

/// 送られた位置を確かめ、受け入れる位置を返す（戻したときはサーバーの位置）。
pub fn on_input(s: &mut Session, shared: &Shared, client: [f32; 3], flags: u128, ctick: u64) -> [f32; 3] {
    let c = cfg();
    // 続きから入った人がまだ前の位置にいる（上の await_resume）: サーバーの位置のまま。来たら、そこから数え直す
    if let Some((sent, near)) = s.ac.mv.resume_wait {
        let tick = s.tick;
        let target = s.position;
        if s.dim_changing.is_none() && client.iter().all(|v| v.is_finite()) && super::dist3(client, target) <= near + c.acceptance && !border_crossed(s, shared, target, client) {
            let st = &mut s.ac.mv;
            st.resume_wait = None;
            st.await_tp = None;
            st.reset_at(client, tick);
            st.vh = 0.0;
            st.last_ctick = ctick;
            s.fall_rebase(client[1]);
            return client;
        }
        if s.dim_changing.is_none() && tick.saturating_sub(sent) >= 20 {
            s.ac.mv.resume_wait = Some((tick, near));
            s.queue(crate::proto::packets::move_player_mode(s.runtime_id, target, s.pitch, s.yaw, s.yaw, 1, s.tick));
        }
        return target;
    }
    if !(c.movement.on() || c.flight.on() || c.phase.on() || c.cancel_phase.on()) {
        return client;
    }
    let tick = s.tick;
    // 数でない位置は受け取らない
    if client.iter().any(|v| !v.is_finite() || v.abs() > 3.0e7) {
        flag(s, "不正な位置", format_args!("{client:?}"));
        return s.position;
    }
    // サーバーが動かした（テレポート・リスポーン・次元・降りる・押し戻し）: 受け取るまで待つ
    let moved_by_server = match s.ac.mv.server_seen {
        Some(seen) => super::dist3(seen, s.position) > 0.01,
        None => !s.ac.mv.started,
    };
    // 今いる所への移動: 待つものは無い（印を残すと、次に来る別の動き＝ピストンの押しなどを移動と見る）
    if !moved_by_server {
        s.ac.mv.tp_sent = false;
    }
    // クリエイティブ・スペクテイターも、送った移動を受け取るまでは元の所を受け入れない（動きの検査はしない）
    let free = matches!(s.game_mode, 1 | 6) && !(s.ac.mv.started && (s.ac.mv.await_tp.is_some() || moved_by_server && s.ac.mv.tp_sent));
    let exempt = free || s.dead || s.body.riding.is_some() || s.block_seat.is_some() || s.body.sleeping.is_some() || s.dim_changing.is_some();
    if exempt {
        let st = &mut s.ac.mv;
        st.await_tp = None;
        st.tp_sent = false;
        st.reset_at(client, tick);
        st.last_ctick = ctick;
        return client;
    }
    // 足もとのチャンクがまだクライアントに届いていない（地形を作っている・読み出している途中）: クライアントは届くまで
    // 宙で止まる・届いた地形の上へ押し戻されるので、落ちない・壁の中・速さを数えない（12/18 #1545 資源3: 新しい地形をよく作る）。
    // 1 tick に動ける長さ（下の「瞬間移動」）は、届いていなくても見る
    let st_last = s.ac.mv.last;
    // ボーダーの壁を越えた: 壁の手前へ置く（チートの検査ではなく壁の決まりなので、記録には残さない）
    if !moved_by_server && s.ac.mv.await_tp.is_none() && border_crossed(s, shared, st_last, client) {
        let to = border_stop(s, shared, st_last, client);
        let fall = s.fall_distance;
        put_back(s, to);
        // 壁に沿って落ちている途中でも、落ちた高さは数え直さない
        s.fall_distance = fall;
        s.ac.mv.last_ctick = ctick;
        return to;
    }
    let k = if ctick > s.ac.mv.last_ctick && s.ac.mv.last_ctick > 0 { (ctick - s.ac.mv.last_ctick).clamp(1, 20) as f32 } else { 1.0 };
    if !moved_by_server && s.ac.mv.await_tp.is_none() && super::dist3(client, st_last) <= 10.0 * k && s.chunk_waiting((client[0].floor() as i32) >> 4, (client[2].floor() as i32) >> 4) {
        let st = &mut s.ac.mv;
        st.reset_at(client, tick);
        st.last_ctick = ctick;
        return client;
    }
    if moved_by_server {
        let st = &mut s.ac.mv;
        if st.await_tp.is_none() {
            st.tp_n = (0, 0);
            st.stale = st.started.then_some(st.last);
        }
        st.tp_strict = std::mem::take(&mut st.tp_sent) && st.started;
        st.tp_n.0 += 1;
        st.await_tp = Some((s.position, tick, tick));
    }
    if let Some((target, since, sent)) = s.ac.mv.await_tp {
        // 取り消したドアの向こう側から送られた位置は、戻し先の近くでも「戻った」と見ない。
        // 前は戻し先から 3 ブロック以内なら受け入れていたので、戻した直後の次の動き（まだ戻しが届いていない・もうドアを越えている）が
        // そのまま通り、断られたドアを連打すると通り抜けられた（12/22 Earth の動画）
        let door = c.cancel_phase.enforce() && !s.ac.mv.guards.is_empty() && crossed_guard(shared, s.dim, target, client, &s.ac.mv.guards).is_some();
        // ボーダーの壁の向こうから送られた位置も同じ（止めた直後は、クライアントがまだ壁を越えた所にいる）
        let behind = door || super::dist3(client, target) <= 12.0 && border_crossed(s, shared, target, client);
        if door {
            // 戻るまで覚えておく
            for g in s.ac.mv.guards.iter_mut() {
                g.1 = tick;
            }
        }
        if flags & (1u128 << input::HANDLED_TELEPORT) != 0 {
            s.ac.mv.tp_n.1 += 1;
        }
        let handled = s.ac.mv.tp_n.1 >= s.ac.mv.tp_n.0;
        let near = super::dist3(client, target) <= 2.5 + c.acceptance
            && (!s.ac.mv.tp_strict || tick.saturating_sub(since) >= ARRIVE_TICKS || arrived(target, client, s.ac.mv.stale, handled));
        s.ac.mv.stale = Some(client);
        if !behind && near {
            let st = &mut s.ac.mv;
            st.await_tp = None;
            st.reset_at(client, tick);
            st.vh = 0.0;
            st.last_ctick = ctick;
            s.fall_rebase(client[1]);
            return client;
        }
        // 受け取らない: 1 秒ごとに送り直す（本物のクライアントは受け取る）
        if tick.saturating_sub(sent) >= 20 {
            s.ac.mv.await_tp = Some((target, since, tick));
            s.queue(crate::proto::packets::move_player_mode(s.runtime_id, target, s.pitch, s.yaw, s.yaw, 1, s.tick));
            if !behind && tick.saturating_sub(since) >= 100 && tick.saturating_sub(since) % 100 < 20 && !c.movement.enforce() {
                // 見るだけの設定: 待ち続けず、クライアントの位置を受け入れる（待っていた位置との高さの差は落ちた分ではない）
                s.ac.mv.await_tp = None;
                s.ac.mv.reset_at(client, tick);
                s.fall_rebase(client[1]);
                return client;
            }
        }
        // テレポートを受け取るまでは、見るだけの設定でも古い位置を受け入れない。受け入れると s.position が古い位置になり、
        // 次の入力で「サーバーが動かした」と見て待つ先が古い位置にすり替わり、1 秒後に古い位置へ送り直していた
        // （12/12 資源4: /tp のたびに元の場所へ戻された）
        return target;
    }

    // 取り消したドア・ブロックを通り抜けた（予測で開いた/消えた間）: 前の位置へ戻す
    if c.cancel_phase.on() && !s.ac.mv.guards.is_empty() {
        s.ac.mv.guards.retain(|(_, t)| tick < t + GUARD_TICKS);
        let from = s.ac.mv.last;
        if let Some(b) = crossed_guard(shared, s.dim, from, client, &s.ac.mv.guards) {
            correct(s, c.cancel_phase, from, "取り消した所を通り抜け", format_args!("{b:?}: {:?} → {:?}", round(from), round(client)));
            if c.cancel_phase.enforce() {
                return from;
            }
        }
    }
    s.ac.mv.last_ctick = ctick;
    let dh = hdist(client, st_last);
    let dy = client[1] - st_last[1];
    // 瞬間移動: 1 tick に 10 ブロック以上（例外の中でも 12 + 速さ）
    let gliding = s.body.gliding;
    let spinning = s.body.age < s.body.spin_until + 10;
    let blink_lim = 10.0 * k + if gliding || spinning { 6.0 } else { 0.0 } + if tick < s.ac.mv.imp_until { s.ac.mv.imp_h * 2.0 } else { 0.0 };
    if dh > blink_lim || dy < -(4.0 * k + 6.0) || dy > 6.0 * k + if tick < s.ac.mv.imp_until { s.ac.mv.imp_v * 3.0 } else { 0.0 } {
        let to = s.ac.mv.good_pos;
        correct(s, c.movement, to, "瞬間移動", format_args!("{:.1} ブロック（水平 {dh:.1}・縦 {dy:.1}）", super::dist3(client, st_last)));
        return if c.movement.enforce() { to } else { client };
    }
    let Some(env) = Env::read(shared, s.dim, st_last, client) else {
        s.ac.mv.reset_at(client, tick);
        return client;
    };
    let fx = &s.body.effects;
    let (jump, lev, slowfall) = (
        fx.level(effects::JUMP_BOOST),
        fx.level(effects::LEVITATION),
        fx.level(effects::SLOW_FALLING),
    );
    let boots = s.inv.armor.get(3).and_then(|a| a.as_ref());
    let depth = boots.map(|b| crate::game::enchant::level(b, 7)).unwrap_or(0);
    let soul = boots.map(|b| crate::game::enchant::level(b, 36)).unwrap_or(0);
    // サーバーが送った動き（ノックバック・爆発・風の弾・トライデントなど）
    if let Some(v) = take_motion(s.runtime_id) {
        let st = &mut s.ac.mv;
        st.imp_h = st.imp_h.max((v[0] * v[0] + v[2] * v[2]).sqrt() * 1.3 + 0.3);
        st.imp_v = st.imp_v.max(v[1].max(0.0) * 1.3 + 0.2);
        st.imp_until = tick + 40;
        st.sim_vy = st.sim_vy.max(v[1]);
        if v[0].hypot(v[2]) > 0.05 {
            st.flung_until = tick + 20;
            s.push_line.clear();
        }
    }
    let st = &mut s.ac.mv;
    if tick >= st.imp_until {
        st.imp_h = 0.0;
        st.imp_v = 0.0;
    }
    let impulse = tick < st.imp_until;
    let ground_old = st.on_ground;
    let ground_new = env.on_ground(client);
    let liquid = env.body_touches(client, 0.1, 0.6, bc::LIQUID) || env.body_touches(st_last, 0.1, 0.6, bc::LIQUID);
    let climb = env.body_touches(client, 0.15, 0.0, bc::CLIMB) || env.body_touches(st_last, 0.15, 0.0, bc::CLIMB);
    let sticky = env.body_touches(client, 0.05, 0.0, bc::STICKY) || env.body_touches(st_last, 0.05, 0.0, bc::STICKY);
    let partial = env.body_touches(client, 0.05, 0.1, bc::PARTIAL);
    let below = env.below(st_last) | env.below(client);
    // 跳ねる床に落ちたら、落ちた速さまで上がれる
    if below & bc::BOUNCE != 0 {
        st.bounce_v = st.bounce_v.max(-st.sim_vy.min(dy) + 0.2).max(0.6);
    } else if ground_new {
        st.bounce_v = 0.0;
    }
    let jumping = flags & ((1u128 << input::JUMPING) | (1u128 << input::START_JUMPING)) != 0 || (ground_old && dy > 0.1);

    // ---- 水平: 出せる速さの上限（バニラと同じ式: 速さ × 摩擦 × 0.91 + 加速） ----
    let mut mult = walk_mult(&s.body);
    if below & bc::SOUL != 0 && soul > 0 {
        mult *= 1.0 + 0.45 * soul as f32;
    }
    let friction = if below & bc::ICE != 0 { 0.989 } else if below & bc::BOUNCE != 0 { 0.8 } else { 0.6 };
    // model_h は許しを足さない物理の上限（次の tick の速さはこれで頭打ち。許しが積み重ならないように）
    let mut model_h = if liquid {
        st.vh * 0.8 + (0.07 + 0.045 * depth as f32) * mult + 0.02
    } else if ground_old {
        let drag = friction * 0.91;
        st.vh * drag + 0.13 * mult * (0.162_771_36 / (drag * drag * drag)).min(1.0) + if jumping { 0.2 * mult } else { 0.0 }
    } else {
        st.vh * 0.91 + 0.026 * mult + if jumping && ground_new { 0.2 * mult } else { 0.0 }
    };
    if gliding || spinning || tick < st.grace_until && st.vh > 0.6 {
        model_h = model_h.max(st.vh + 0.4).max(3.5);
    }
    let mut allow_h = model_h * (1.0 + 0.05) + 0.06 + c.acceptance * 0.1;
    if impulse {
        allow_h += st.imp_h;
    }
    let excess_h = (dh - allow_h * k).max(0.0);
    st.vh = (dh / k).min(model_h);

    // ---- 縦: 上がれる量と、重力で落ちる予測 ----
    let vert_free = liquid || lev > 0 || gliding || spinning || tick < st.grace_until;
    let mut allow_up = if ground_old { 0.42 + 0.1 * jump as f32 } else { st.sim_vy };
    if ground_old || ground_new || partial {
        allow_up = allow_up.max(0.6);
    }
    if climb {
        allow_up = allow_up.max(0.3);
    }
    if sticky {
        allow_up = allow_up.max(0.2);
    }
    if st.bounce_v > 0.0 {
        allow_up = allow_up.max(st.bounce_v);
    }
    if impulse {
        allow_up = allow_up.max(st.imp_v);
    }
    let excess_v = if vert_free { 0.0 } else { (dy - (allow_up + 0.06) * k).max(0.0) };
    // 重力の予測より上にいる（落ちない・浮く）
    let air = !ground_new && !ground_old && !liquid && !climb && !sticky && !impulse && slowfall == 0 && !vert_free && !partial;
    let pred = st.sim_vy;
    if air && st.bounce_v <= 0.0 && pred < -0.05 && dy > pred + 0.1 {
        st.hover += 1;
    } else if ground_new || liquid || climb {
        st.hover = 0;
    } else {
        st.hover = st.hover.saturating_sub(1);
    }
    // 次の tick の予測（空中なら重力。落ち方がクライアントより速ければ、クライアントの値から）
    st.sim_vy = if ground_new {
        0.0
    } else if !air || ground_old || dy < pred - 0.02 {
        (dy / k - 0.08) * 0.98
    } else {
        (pred - 0.08) * 0.98
    };
    if slowfall > 0 {
        st.sim_vy = st.sim_vy.max(-0.1);
    }
    st.on_ground = ground_new;
    // 戻す先（飛ぶ）: 立っている所に加えて、はしご・足場・つた・水の中も「支えのある所」として覚える。
    // 12/14 Earth: 足場を上り下りしたり足場の橋を渡ったりしている間は地面と見ず、戻す先が最後に地面に立った所（下・横へ離れた所）のままだった
    if (ground_new || climb || liquid) && !env.inside_full(client) {
        st.ground_pos = client;
    }

    // ---- 壁抜け: 丸ごとのブロックへ入り、2 tick 続いた ----
    let inside_now = env.inside_full(client);
    let inside_before = env.inside_full(st_last);
    let mut phase_hit: Option<[f32; 3]> = None;
    if c.phase.on() {
        if inside_now && !inside_before && dh + dy.abs() > 0.05 {
            st.phase_pending = Some((st_last, tick));
        } else if !inside_now {
            st.phase_pending = None;
        }
        // 長い 1 歩は途中も見る（1 tick で壁を抜ける）
        let len = super::dist3(client, st_last);
        if !inside_now && !inside_before && len > 0.8 && !impulse {
            let n = (len / 0.25).ceil() as i32;
            let mut hits = 0;
            for i in 1..n {
                let t = i as f32 / n as f32;
                let p = [st_last[0] + (client[0] - st_last[0]) * t, st_last[1] + (client[1] - st_last[1]) * t, st_last[2] + (client[2] - st_last[2]) * t];
                if env.inside_full(p) {
                    hits += 1;
                }
            }
            if hits >= 2 {
                phase_hit = Some(st_last);
            }
        }
        if let Some((from, at)) = st.phase_pending {
            if inside_now && tick > at && tick - at >= 1 {
                phase_hit = Some(from);
            }
        }
    }
    if let Some(to) = phase_hit {
        s.ac.mv.phase_pending = None;
        correct(s, c.phase, to, "壁抜け", format_args!("{:?} → {:?}", round(st_last), round(client)));
        return if c.phase.enforce() { to } else { client };
    }

    // ---- 飛ぶ ----
    let st = &mut s.ac.mv;
    let hover_lim = if c.strict { 10 } else { 20 };
    if st.hover >= hover_lim && c.flight.on() {
        // 足元のチャンクがまだ無い（地形を作っている途中）と、クライアントはその場で止まって待つ。浮いて見えるが不正ではない
        let pos = crate::world::bedrock::ChunkPos { x: (client[0].floor() as i32) >> 4, z: (client[2].floor() as i32) >> 4, dim: s.dim };
        if shared.world_in(s.dim).is_some_and(|w| !w.has_chunk(pos, &shared.blocks, shared.fallback_block)) {
            s.ac.mv.hover = 0;
            return client;
        }
        let st = &mut s.ac.mv;
        let to = st.ground_pos;
        let h = st.hover;
        st.hover = 0;
        correct(s, c.flight, to, "飛ぶ", format_args!("重力より上に {h} tick（縦 {dy:.2}・予測 {pred:.2}）"));
        return if c.flight.enforce() { to } else { client };
    }

    // ---- 速すぎる・上がりすぎる: ずれを貯める ----
    let (excess, why, kind_mode) = if excess_v > excess_h { (excess_v, "飛ぶ(上昇)", c.flight) } else { (excess_h, "速すぎる", c.movement) };
    let excess = if kind_mode.on() { excess } else { 0.0 };
    if excess > 0.0 && excess >= st.why_val * 0.5 {
        st.why = why;
        st.why_val = excess;
    }
    st.drift = st.drift * 0.9 + excess;
    if st.drift > c.distance_threshold {
        let since = *st.out_since.get_or_insert(tick);
        if tick - since >= c.duration_ticks {
            st.score += 1.0;
        }
    } else {
        st.out_since = None;
        st.score = (st.score - 0.05).max(0.0);
        st.why_val = 0.0;
        if !inside_now {
            st.good_pos = client;
        }
    }
    if st.score >= c.score_threshold {
        let (to, why, drift) = (st.good_pos, st.why, st.drift);
        let mode = if why == "速すぎる" { c.movement } else { c.flight };
        correct(s, mode, to, why, format_args!("ずれ {drift:.2}（水平 {dh:.2}/上限 {allow_h:.2}・縦 {dy:.2}/上限 {allow_up:.2}）"));
        return if mode.enforce() { to } else { client };
    }
    s.ac.mv.last = client;
    client
}

fn round(p: [f32; 3]) -> [f32; 3] {
    p.map(|v| (v * 100.0).round() / 100.0)
}

/// サーバーの位置 to へ置き、クライアントがそこへ来るまで送られた位置を受け入れない
fn put_back(s: &mut Session, to: [f32; 3]) {
    let tick = s.tick;
    s.teleport(to);
    let st = &mut s.ac.mv;
    st.await_tp = Some((to, tick, tick));
    st.tp_strict = true;
    st.tp_sent = false;
    st.stale = None;
    st.tp_n = (1, 0);
    st.reset_at(to, tick);
    st.vh = 0.0;
    st.server_seen = Some(to);
}

/// 戻す（enforce）か、記録だけ（observe）
fn correct(s: &mut Session, mode: Mode, to: [f32; 3], kind: &'static str, detail: std::fmt::Arguments) {
    flag(s, kind, detail);
    // 戻す先が遠い（最後に地面にいた所・ずれが小さかった最後の所が何秒も前の所のまま）ときは、ひとつ前に受け入れた位置へ戻す。
    // BDS（server-auth-with-rewind）はサーバーで動かした今の位置へ直すだけで、何秒も前の所へは戻さない。
    // 12/18 #1545 資源3: 山を下りている途中に山頂付近へ戻された（下りで地面のない tick が続くと、戻す先が山頂のまま残る）
    let to = if super::dist3(to, s.position) > FAR_BACK && s.ac.mv.started { s.position } else { to };
    if mode.enforce() {
        crate::game::stall::corrected(&s.identity.display_name, kind);
        put_back(s, to);
    } else {
        let st = &mut s.ac.mv;
        st.drift = 0.0;
        st.score = 0.0;
        st.out_since = None;
        st.hover = 0;
    }
}

/// PlayerAuthInput を処理し終えたら呼ぶ（このあとサーバーが動かしたら、次の入力で分かる）
pub fn after_input(s: &mut Session) {
    let p = s.position;
    s.push_line.mark(p);
    s.ac.mv.server_seen = Some(p);
    if s.ac.mv.await_tp.is_none() {
        s.ac.mv.last = p;
    }
    let tick = s.tick;
    let t = &mut s.ac.mv.trail;
    if t.back().is_none_or(|x| x.0 != tick || x.1 != p) {
        t.push_back((tick, p));
        while t.len() > 24 || t.front().is_some_and(|x| x.0 + 4 < tick) {
            t.pop_front();
        }
    }
}

/// 足もとにいるか（壊す時間の空中 ×5 に使う）
pub fn on_ground(s: &Session) -> bool {
    s.ac.mv.on_ground || !s.ac.mv.started
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 直しで送る高さは、どの高さの床でも足が床の面より下にならない（下がるのは f32 の丸め）。上へも離れすぎない
    #[test]
    fn shove_eye_never_below_floor() {
        let mut low = 0;
        for y in -64..=400 {
            for half in [0.0f32, 0.5] {
                let floor = y as f32 + half;
                // 積み上げで押された人の位置（1 段ずつ足した値）も、1 回で出した値も
                for eye in [floor + 1.62, (floor - 1.0 + 1.62) + 1.0] {
                    let feet = shove_eye([0.5, eye, 0.5])[1] as f64 - 1.62;
                    assert!(feet >= floor as f64 && feet < floor as f64 + 1e-4, "床 {floor}: 足 {feet}");
                    low += (eye as f64 - 1.62 < floor as f64) as u32;
                }
            }
        }
        // 足さないと下になる高さが本当にある
        assert!(low > 100, "{low}");
        // BDS 1.26.70.3: 床 104 で 105.62001
        assert_eq!(shove_eye([0.0, 105.62, 0.0])[1], 105.62001);
    }

    /// 直しの間合い（BDS 1.26.70.3 の測定）
    #[test]
    fn pull_fix_only_when_left_behind() {
        // 床 104 へ引き上げ: まだ 103（遅れ）・落ち始めた 102.92 は送る。半分まで来た 103.5・着いた 104 は送らない
        assert!(pull_fix_now(-1.0) && pull_fix_now(-1.08));
        assert!(!pull_fix_now(-0.5) && !pull_fix_now(0.0));
        // 送ったあとは、押し上げと同じ 6 tick おき
        assert_eq!(shove_step(-1.0, 101, 100, 100), ShoveStep::Wait);
        assert_eq!(shove_step(-1.0, 106, 100, 100), ShoveStep::Fix);
    }

    #[test]
    fn shove_step_like_bds() {
        // 従わない客: 押した次の tick から 6 tick ごと。40 tick であきらめる
        let run = |off: f32| {
            let (mut last, mut sent) = (0, vec![]);
            for t in 100..160u64 {
                match shove_step(off, t, 100, last) {
                    ShoveStep::Fix => {
                        last = t;
                        sent.push(t - 100);
                    }
                    ShoveStep::FixOnce => {
                        sent.push(t - 100);
                        break;
                    }
                    ShoveStep::Done => break,
                    ShoveStep::Wait => {}
                }
            }
            sent
        };
        assert_eq!(run(-1.0), [1, 7, 13, 19, 25, 31, 37]);
        assert_eq!(run(-0.8), run(-1.0));
        // 先の壁で 0.2 だけ押された: 10 tick 後に 1 回
        assert_eq!(run(-0.2), [10]);
        // 着いた・先へ行った
        assert!(run(0.0).is_empty() && run(0.7).is_empty());
        // 押した tick の入力と、自分で押される途中（半分）の入力には送らない（遅れ 0 の客）
        assert_eq!(shove_step(-1.0, 100, 100, 0), ShoveStep::Wait);
        assert_eq!(shove_step(-0.5, 101, 100, 0), ShoveStep::Wait);
        // 続けて押されても、前の直しから 6 tick は空ける
        assert_eq!(shove_step(-1.0, 107, 105, 102), ShoveStep::Wait);
        assert_eq!(shove_step(-1.0, 108, 105, 102), ShoveStep::Fix);
    }

    /// 近い移動: 元の所からの入力（歩いて動いていても）は着いたと見ない。着いた入力は、歩いて少しずれていても見る
    #[test]
    fn arrive_only_at_target() {
        let t = [19.5, 65.62, 20.5];
        let mut prev = [18.4, 65.62, 20.5];
        for _ in 0..8 {
            let c = [prev[0] - 0.2158, prev[1], prev[2]];
            assert!(!arrived(t, c, Some(prev), false));
            prev = c;
        }
        assert!(arrived(t, [19.28, 65.62, 20.5], Some(prev), false));
        assert!(arrived(t, [19.5, 65.0, 21.0], Some(prev), false));
        // 止まったまま 1 ブロック横・上
        for o in [[20.5, 65.62, 20.5], [19.5, 64.62, 20.5]] {
            assert!(!arrived(t, o, Some(o), false) && !arrived(t, o, None, false));
        }
        assert!(arrived(t, t, None, false));
        // 0.3 ずつ運ぶ移動の途中（遅れの分だけ手前にいる）は見ない。印を全部返していれば、歩いてずれていても見る
        assert!(!arrived(t, [19.2, 65.62, 20.5], Some([18.9, 65.62, 20.5]), false));
        assert!(arrived(t, [19.28, 65.62, 20.5], Some([19.2, 65.62, 20.5]), true));
    }

    const AIR: u32 = 100;
    const SCAFFOLD: u32 = 101;
    const STONE: u32 = 102;

    fn table() {
        let mut m = std::collections::HashMap::new();
        m.insert(AIR, bc::Info { cls: 0, boxes: vec![] });
        m.insert(SCAFFOLD, bc::Info { cls: bc::CLIMB | bc::TOP, boxes: vec![] });
        m.insert(STONE, bc::Info { cls: bc::SOLID | bc::FULL | bc::OPAQUE_FULL, boxes: vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]] });
        bc::init_for_test(m);
    }

    /// x,z は -2..=2、y は 60..=99。床 y=70 は石、(0, 71..=85, 0) は足場の柱
    fn world() -> Env<'static> {
        table();
        let min = [-2, 60, -2];
        let size = [5usize, 40, 5];
        let mut rids = vec![AIR; size[0] * size[1] * size[2]];
        let mut set = |p: [i32; 3], r: u32| {
            let d = [(p[0] - min[0]) as usize, (p[1] - min[1]) as usize, (p[2] - min[2]) as usize];
            rids[(d[0] * size[2] + d[2]) * size[1] + d[1]] = r;
        };
        for x in -2..=2 {
            for z in -2..=2 {
                set([x, 70, z], STONE);
            }
        }
        for y in 71..=85 {
            set([0, y, 0], SCAFFOLD);
        }
        Env { min, size, rids, dim: 0, sh: None }
    }

    #[test]
    fn piston_push_counts_as_impulse() {
        let mut st = MoveState::default();
        st.hover = 7;
        // 上へ 1.0 押された: 縦は 1.0 より多く上がれる・水平は変えない
        st.note_push(1, 1.0, 100);
        assert!(st.imp_v >= 1.0 && st.imp_h == 0.0 && st.imp_until >= 110 && st.hover == 0);
        // 下へ押されても上がれる量は増やさない
        let mut d = MoveState::default();
        d.note_push(1, -1.0, 100);
        assert_eq!(d.imp_v, 0.0);
        // 横へ押された（西向き = 負）: 水平だけ
        let mut h = MoveState::default();
        h.note_push(0, -0.5, 100);
        assert!(h.imp_h >= 0.5 && h.imp_v == 0.0);
    }

    #[test]
    fn scaffold_top_is_ground() {
        let env = world();
        // 柱の上（足 86.0。f32 の目 87.62 − 1.62 は 86.0000… になる）
        assert!(env.on_ground([0.5, 86.0 + EYE, 0.5]));
        // 柱の上の端（体の幅が少しかかる）
        assert!(env.on_ground([1.25, 86.0 + EYE, 0.5]));
        // 柱の中（上っている途中）は地面ではないが、登れるマス
        assert!(!env.on_ground([0.5, 80.3 + EYE, 0.5]));
        assert!(env.body_touches([0.5, 80.3 + EYE, 0.5], 0.15, 0.0, bc::CLIMB));
        // 足場は壁ではない（中に入っても壁抜けにしない）
        assert!(!env.inside_full([0.5, 80.3 + EYE, 0.5]));
        // 柱の横の宙（足場に触れていない）は地面ではない
        assert!(!env.on_ground([2.0, 86.0 + EYE, 2.0]));
        // 石の床
        assert!(env.on_ground([1.5, 71.0 + EYE, 1.5]));
        // 奈落の床（ブロックは無いが、クライアントはここで止まる）。その上と下は宙
        assert!(env.on_ground([0.5, -104.0 + EYE, 0.5]));
        assert!(!env.on_ground([0.5, -103.5 + EYE, 0.5]) && !env.on_ground([0.5, -110.0 + EYE, 0.5]));
    }
}
