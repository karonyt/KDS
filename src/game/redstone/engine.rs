//! レッドストーンの計算（ワールドの読み書きは `World` を通す。単体テストでは表のワールドを使う）。
//!
//! 統合版の時間の決まり（12/6 BDS 1.26.66 で撮って合わせた。tick = ゲームの tick、1 rt = 2 tick）:
//! - 回路の計算（eval）は 2 tick に 1 回（偶数の tick）。
//! - 信号の源（レバー・ボタン・レッドストーンブロック・感圧板・観察者など）の変化は、2 tick 後から回路に見える
//!   （変化した tick を T として、T+2 以降の最初の eval）。それまでの回路は前の状態を見る（`pview`）。
//! - 線（レッドストーンの粉）は同じ eval の中で一度に届く。ランプ・ピストン・ドアなど受ける側も同じ eval で動く。
//! - リピーターは入力の変化を見た eval から (遅延-1) rt 後に出力を変える。出力が入ったら最低でも遅延 rt の間は入れたまま（短いパルスを延ばす）。
//! - たいまつ・コンパレーターは入力を見た eval で変わる。ただしキャパシタ（たいまつ・リピーター・コンパレーター）が
//!   ほかのキャパシタの変化を見るのは次の eval（同じ eval の中では前の値を読む）。
//! - ランプは信号が切れてから 2 rt 後に消える。
//! - 観察者は前のブロックが変わった 2 tick 後に入り、さらに 2 tick 後に切れる。
//! - たいまつは 60 tick の間に 8 回消えると焼き切れ、まわりのブロックが変わるまで消えたまま。
//! - ピストン: 動力を見た eval で PistonArm を State 1 に、次の tick に動くブロック（moving_block）と頭、
//!   その次に音と State 2、その次に動いたブロックが落ち着く。押せるのは 12 個まで。
//!
//! 軽さ: 毎 tick 全部を見ない。変わった位置のまわりだけを「触った」として次の eval で見直す。
//! 線は触った線のつながり（網）だけを、強さの段ごとに一度で計算する（同じ線を何度も更新しない）。
//! 1 tick の仕事の上限 `MAX_WORK` を超えたら残りを次の eval へ回す。

use super::kind::{opp, side, Plate, Table, BREAKS, HAS_BE, HONEY, HORIZ, IMMOVABLE, JUKEBOX, K, LIQUID, MEASURABLE, P, SLIME};
use crate::data::Blocks;
use crate::game::blocks::state::{self, V};
use crate::proto::nbt::{Compound, Value};
use super::kind::{Map as HashMap, Set as HashSet};
use std::collections::{BTreeMap, VecDeque};

mod piston;

/// 1 tick の仕事（触った位置を調べる・線を計算する・部品を評価する、の数）の上限
pub const MAX_WORK: usize = 10_000;
/// 1 つの網の線の数の上限
pub const MAX_NET: usize = 8192;
/// ピストンが押せる数
pub const PUSH_LIMIT: usize = 12;

/// ワールドへの出入り口
pub trait World {
    fn get(&mut self, p: P) -> u32;
    fn set(&mut self, p: P, rid: u32);
    /// 書くが、見た目（プレイヤーへの知らせ）は 2 tick 後（BDS はキャパシタから来た線の見た目を次の eval で送る）
    fn set_late(&mut self, p: P, rid: u32) {
        self.set(p, rid)
    }
    /// 空の光（0〜15。時刻・天気は引かない）
    fn sky(&mut self, _p: P) -> u8 {
        15
    }
    fn be(&mut self, p: P) -> Option<Compound>;
    fn set_be(&mut self, p: P, be: Option<Compound>);
    /// そのチャンクを動かしてよいか（近くにプレイヤーがいる）
    fn active(&mut self, p: P) -> bool;
    fn fx(&mut self, fx: Fx);
    fn blocks(&self) -> &Blocks;
    /// アイテムの名前 → 1 つの場所に積める数
    fn max_stack(&self, name: &str) -> u8;
    /// TNT に火がつくか（gamerule tntexplodes）
    fn tnt_ignites(&self) -> bool {
        true
    }
}

/// 音・ブロックエンティティ・ほかの仕組みへの知らせ
#[derive(Clone, Debug, PartialEq)]
pub enum Fx {
    Sound(&'static str, P, i32),
    /// BlockActorData を送る（ワールドへは書かない。書くものは set_be で別に書く）
    Be(P, Compound),
    /// コマンドブロックの信号
    Cmd(P, bool),
    /// TNT に火がついた（ブロックはもう消してある）
    Tnt(P),
    /// 火のついた TNT が爆発する
    Explode(P),
    /// ディスペンサー・ドロッパーが 1 個出す（面, ドロッパーか）
    Dispense(P, u8, bool),
    /// 音符ブロック（楽器, 高さ）
    Note(P, i32, i32),
    /// 上に頭のある音符ブロック（楽器, 音符の値）
    Head(P, i32, i32),
    /// ピストンで壊れた（ドロップを出す。ブロックエンティティがあれば中身・模様もドロップへ。ワールドからはもう消してある）
    Drop(P, u32, Option<Compound>),
    /// ピストンで動かす・壊す前に、開いている画面を閉じて中身をワールドへ書く（ブロックエンティティを持つもの）
    Unload(Vec<P>),
    /// ピストンで動いて落ち着いた（かまど・醸造台が燃えていれば続ける）
    Attach(P),
    Bell(P),
    /// ピストンが動かし始めた位置。まわりの、支えの要る物を確かめ直す
    /// （BDS 1.26.70.3: 動く石の横に付いた松明は落ちる。12/10 までは宙に残っていた）
    Support(Vec<P>),
    /// ピストンで動くブロック（元の位置）・向き・進み（0.5 / 1.0）。その先にいるエンティティ（モブ・落ちている物・人）を押し出す。
    /// BDS 1.26.70.3 で測った: 動き始めの tick に 0.5・次の tick に 1.0 のところまで、体の箱の端をブロックの前の面にそろえる
    /// 押す: 動くブロックの位置・向き・進み・最後の 1 つがピストンの頭か（頭に押された刺さった矢は横なら刺さったまま）
    Shove(Vec<(P, u32)>, u8, f32, bool),
}

#[derive(Clone, Debug)]
enum Task {
    /// 線の形を直す
    Shape(P),
    ObsOn(P),
    ObsOff(P),
    LampOff(P),
    /// 観察者の前のランプ（BDS は観察者が入った次の tick に点ける）
    LampOn(P),
    /// ディスペンサー・ドロッパーが出す
    Fire(P),
    /// 観察者の後ろのピストン（BDS は観察者が入った次の tick に伸び始める）。(ピストン, 観察者)
    ObsPiston(P, P),
    LampOffFront(P),
    /// ピストンの動きの段
    Piston(P),
    /// 感圧板を見直す
    Plate(P),
    /// 火のついた TNT
    Tnt(P),
    /// 的ブロックの信号を切る
    TargetOff(P),
}

/// ピストンの動き
#[derive(Clone, Debug)]
struct Move {
    extend: bool,
    face: u8,
    sticky: bool,
    /// 動かすブロック（元の位置, ブロック）
    blocks: Vec<(P, u32)>,
    /// 壊すブロック
    breaks: Vec<(P, u32)>,
    step: u8,
    /// 動かすブロックのブロックエンティティ（blocks と同じ並び。行き先の座標に直したもの）
    bes: Vec<Option<Compound>>,
    /// 運ぶ・壊すブロックエンティティの元の位置（動き出す前に画面を閉じる）
    be_ps: Vec<P>,
}

/// エンジンの状態（ワールドのブロックの状態にない、少しの記録だけ）
#[derive(Default)]
pub struct Engine {
    now: u64,
    /// 最後に見た 1 日の時刻（日照センサーを切り替えた瞬間の信号に使う）
    day_time: i64,
    /// 雨・雷（日照センサー）
    day_storm: (bool, bool),
    /// 回路が見ている信号の源（位置 → (見えている状態, まだ見えていない変化 (tick, 状態))）
    pview: HashMap<P, (u32, VecDeque<(u64, u32)>)>,
    /// eval の tick → 触った位置
    touch_at: BTreeMap<u64, Vec<P>>,
    /// 次の eval で評価するキャパシタ
    caps_next: HashSet<P>,
    /// tick → 予約の仕事
    tasks: BTreeMap<u64, Vec<Task>>,
    /// リピーター: 次に出力を変える tick
    rep_due: HashMap<P, u64>,
    /// リピーター: 出力が入った tick（短いパルスを延ばす）
    rep_on_since: HashMap<P, u64>,
    /// コンパレーターの出力の強さ
    pub comp_out: HashMap<P, u8>,
    /// たいまつが消えた tick（焼き切れ）
    torch_offs: HashMap<P, Vec<u64>>,
    burned: HashSet<P>,
    /// ランプを消す予約
    lamp_off: HashMap<P, u64>,
    /// この tick に消すか決めるランプ
    lamp_due: Vec<P>,
    /// 観察者が切れて消すと決めたランプ
    front_off: HashSet<P>,
    /// 観察者の予約済み
    obs_pending: HashSet<P>,
    /// 受ける部品の前の信号（立ち上がりで動くもの）
    cons_pow: HashMap<P, bool>,
    /// 口を動かし始めた tick（頭）
    mouth_since: HashMap<P, u64>,
    /// ピストンの動き
    moves: HashMap<P, Move>,
    /// 動きの途中の moving_block → ピストン
    moving: HashMap<P, P>,
    /// 押されている感圧板（離れて戻す時刻）
    plates: HashMap<P, u64>,
    /// 感圧板の上に乗っている数（最後に見た tick の）
    plate_counts: HashMap<P, (u32, u32)>,
    /// 日照センサー
    pub daylight: HashSet<P>,
    /// 当たった的ブロック（位置 → (強さ, 切れる tick)）
    target_on: HashMap<P, (u8, u64)>,
    /// 1 tick の仕事
    work: usize,
    /// 上限を超えた（位置, 数）。外でログに出す
    pub overflow: Vec<(P, usize)>,
    /// 数（試験・計測用）
    pub stats: Stats,
}

#[derive(Default, Clone, Debug)]
pub struct Stats {
    pub evals: u64,
    pub wires: u64,
    pub caps: u64,
    pub cons: u64,
    pub writes: u64,
    pub reads: u64,
}

fn now_eval(t: u64) -> u64 {
    // T 以上の最初の偶数
    t + (t & 1)
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn now(&self) -> u64 {
        self.now
    }

    /// 予約がまだあるか（試験用）
    pub fn idle(&self) -> bool {
        self.touch_at.is_empty() && self.caps_next.is_empty() && self.tasks.is_empty() && self.rep_due.is_empty() && self.pview.is_empty() && self.moves.is_empty()
    }

    fn task(&mut self, at: u64, t: Task) {
        self.tasks.entry(at).or_default().push(t);
    }

    fn touch(&mut self, at: u64, p: P) {
        self.touch_at.entry(now_eval(at)).or_default().push(p);
    }

    // ---- 読む ----

    /// 回路から見たブロック（信号の源は 2 tick 遅れて見える）
    fn rget(&mut self, w: &mut dyn World, p: P) -> u32 {
        self.stats.reads += 1;
        if !self.pview.is_empty() {
            if let Some((seen, _)) = self.pview.get(&p) {
                return *seen;
            }
        }
        w.get(p)
    }

    fn kind(&mut self, t: &Table, w: &mut dyn World, p: P) -> K {
        let r = self.rget(w, p);
        let k = t.kind(r);
        self.comp_known(w, p, k);
        k
    }

    /// 点いているのに強さを覚えていないコンパレーター（comp_out に無い）の強さを決める。
    /// BDS から移したワールドや、強さが変わらないので KDS が一度も計算していないコンパレーター（例: 全部を止めたクラフターを
    /// 読む「9 の基準」）は comp_out に無く、前は点いていれば 15 とみなしていた。#1593 資源1 の金ブロックの装置では、
    /// 基準 9 を横から受けるコンパレーターが「後ろ 9 < 横 15」で点かず、クラフターが作らなかった
    /// （BDS 1.26.70.3 は読み込んだときに計算し直し、横 9 で点いて作った。ticket-ops/incident-1593-crafter）。
    /// ここでは記録（ブロックエンティティの OutputSignal。BDS が書いた強さ）を使い、次の eval で計算し直す。
    fn comp_known(&mut self, w: &mut dyn World, q: P, k: K) {
        if let K::Comparator { on: true, .. } = k {
            if !self.comp_out.contains_key(&q) {
                let v = w.be(q).and_then(|b| b.int("OutputSignal")).filter(|v| (1..=15).contains(v)).unwrap_or(15) as u8;
                self.comp_out.insert(q, v);
                self.caps_next.insert(q);
            }
        }
    }

    /// q の部品が面 f の向こう（隣）へ出す信号（線を除く）
    fn out_toward(&self, q: P, k: K, f: u8) -> u8 {
        match k {
            K::RsBlock => 15,
            K::Lever { on: true, .. } | K::Button { on: true, .. } | K::Hook { on: true, .. } | K::Lectern { on: true } => 15,
            K::PressurePlate { power, .. } | K::Daylight { power, .. } => power,
            K::Target { .. } => self.target_on.get(&q).map_or(0, |x| x.0),
            K::Sculk => crate::game::mobs::sculk::power_at(q),
            K::Torch { lit: true, att } if f != att => 15,
            K::Repeater { on: true, inp, .. } if f == opp(inp) => 15,
            K::Comparator { on, inp, .. } if f == opp(inp) => self.comp_out.get(&q).copied().unwrap_or(if on { 15 } else { 0 }),
            K::Observer { face, on: true } if f == opp(face) => 15,
            _ => 0,
        }
    }

    /// q の部品が面 f の向こうのブロックへ入れる「強い」信号
    fn strong_out(&self, q: P, k: K, f: u8) -> u8 {
        match k {
            K::Torch { lit: true, att } if f == 1 && att != 1 => 15,
            K::Lever { on: true, att } | K::Button { on: true, att, .. } | K::Hook { on: true, att } if f == att => 15,
            K::PressurePlate { power, .. } if f == 0 => power,
            K::Lectern { on: true } if f == 0 => 15,
            // スカルクセンサーは下のブロックへ強く（Java の getDirectSignal は上向きだけ）
            K::Sculk if f == 0 => crate::game::mobs::sculk::power_at(q),
            K::Repeater { on: true, inp, .. } if f == opp(inp) => 15,
            K::Comparator { on, inp, .. } if f == opp(inp) => self.comp_out.get(&q).copied().unwrap_or(if on { 15 } else { 0 }),
            K::Observer { face, on: true } if f == opp(face) => 15,
            _ => 0,
        }
    }

    /// ブロック x に入っている強い信号
    fn strong_into(&mut self, t: &Table, w: &mut dyn World, x: P) -> u8 {
        let mut m = 0;
        for f in 0..6u8 {
            let q = side(x, f);
            let k = self.kind(t, w, q);
            m = m.max(self.strong_out(q, k, opp(f)));
            if m >= 15 {
                break;
            }
        }
        m
    }

    /// ブロック x に線から入っている弱い信号（上に乗った線・x を指す横の線）
    fn weak_into(&mut self, t: &Table, w: &mut dyn World, x: P) -> u8 {
        let mut m = 0;
        let up = side(x, 1);
        if let K::Wire { power } = self.kind(t, w, up) {
            m = power;
        }
        for f in HORIZ {
            let q = side(x, f);
            if let K::Wire { power } = self.kind(t, w, q) {
                if power > m && self.wire_points(t, w, q)[horiz_index(opp(f))] {
                    m = power;
                }
            }
        }
        m
    }

    /// 伝導体 x が持っている信号（強い信号・線からの弱い信号の大きい方）
    fn held(&mut self, t: &Table, w: &mut dyn World, x: P) -> u8 {
        let s = self.strong_into(t, w, x);
        if s >= 15 {
            s
        } else {
            s.max(self.weak_into(t, w, x))
        }
    }

    /// 位置 x に来ている信号（ScriptAPI の onRedstoneUpdate。src/script/host/blockcomp.rs）
    pub fn input_power(&mut self, t: &Table, w: &mut dyn World, x: P) -> u8 {
        self.power_at(t, w, x, None)
    }

    /// 受ける部品の位置 x に来ている信号（except の面からは受けない）
    fn power_at(&mut self, t: &Table, w: &mut dyn World, x: P, except: Option<u8>) -> u8 {
        let mut m = 0;
        for f in 0..6u8 {
            if Some(f) == except {
                continue;
            }
            let q = side(x, f);
            let r = self.rget(w, q);
            let k = t.kind(r);
            self.comp_known(w, q, k);
            let v = match k {
                K::Wire { power } => {
                    if f == 1 {
                        power
                    } else if f >= 2 && power > m && self.wire_points(t, w, q)[horiz_index(opp(f))] {
                        power
                    } else {
                        0
                    }
                }
                // 的ブロックは信号の源で、伝導体でもある（BDS 1.26.70.3: 線・下のたいまつで付けたたいまつが消える）
                _ if k.is_source() || k.is_capacitor() => {
                    let o = self.out_toward(q, k, opp(f));
                    if o < 15 && t.conductor(r) {
                        o.max(self.held(t, w, q))
                    } else {
                        o
                    }
                }
                _ if jukebox_on(t, r, q) => 15,
                _ if t.conductor(r) => self.held(t, w, q),
                _ => 0,
            };
            m = m.max(v);
            if m >= 15 {
                break;
            }
        }
        m
    }

    /// 線の入力（線以外から）
    fn wire_base(&mut self, t: &Table, w: &mut dyn World, p: P) -> u8 {
        let mut m = 0;
        for f in 0..6u8 {
            let q = side(p, f);
            let r = self.rget(w, q);
            let k = t.kind(r);
            self.comp_known(w, q, k);
            let v = match k {
                K::Wire { .. } => 0,
                _ if k.is_source() || k.is_capacitor() => {
                    let o = self.out_toward(q, k, opp(f));
                    if o < 15 && t.conductor(r) {
                        o.max(self.strong_into(t, w, q))
                    } else {
                        o
                    }
                }
                _ if jukebox_on(t, r, q) => 15,
                _ if t.conductor(r) => self.strong_into(t, w, q),
                _ => 0,
            };
            m = m.max(v);
            if m >= 15 {
                break;
            }
        }
        m
    }

    // ---- 線のつながり ----

    /// 線 p の 4 方向（北・東・南・西）のつながり: (横, 上の線, 下の線)
    fn wire_links(&mut self, t: &Table, w: &mut dyn World, p: P) -> [(bool, bool, bool); 4] {
        let above = self.rget(w, side(p, 1));
        let above_blocks = t.conductor(above);
        let below = self.rget(w, side(p, 0));
        let can_down = t.full_solid(below);
        let mut out = [(false, false, false); 4];
        for (i, f) in HORIZ.iter().copied().enumerate() {
            let q = side(p, f);
            let rq = self.rget(w, q);
            let kq = t.kind(rq);
            let s = kq.is_wire() || connectable(kq, opp(f)) || t.wire_link(rq);
            let up = !above_blocks && t.kind(self.rget(w, side(q, 1))).is_wire();
            let down = can_down && !(t.face_solid(rq, 1) && t.conductor(rq)) && t.kind(self.rget(w, side(q, 0))).is_wire();
            out[i] = (s, up, down);
        }
        out
    }

    /// 線が信号を入れる横の面（北・東・南・西）。つながりが無ければ 4 方向、1 つなら反対側も。
    fn wire_points(&mut self, t: &Table, w: &mut dyn World, p: P) -> [bool; 4] {
        let l = self.wire_links(t, w, p);
        shape_faces(&l.map(|(a, b, c)| a || b || c))
    }

    /// 線の形の状態（redstone_north など）
    fn wire_shape(&mut self, t: &Table, w: &mut dyn World, p: P, rid: u32) -> u32 {
        let l = self.wire_links(t, w, p);
        // 統合版: 下の段へのつながりは形に出ない（下へだけつながる線は 4 方向とも none。BDS で確かめた）
        let any = l.iter().filter(|x| x.0 || x.1 || x.2).count();
        let faces = if any > 0 && !l.iter().any(|x| x.0 || x.1) { [false; 4] } else if any > 1 { l.map(|(a, b, _)| a || b) } else { shape_faces(&l.map(|(a, b, _)| a || b)) };
        let names = ["redstone_north", "redstone_east", "redstone_south", "redstone_west"];
        let mut ch: Vec<(&str, V)> = vec![];
        for i in 0..4 {
            let v = if !faces[i] {
                "none"
            } else if l[i].1 && t.face_solid(self.rget(w, side(p, HORIZ[i])), opp(HORIZ[i])) {
                "up"
            } else {
                "side"
            };
            ch.push((names[i], V::S(v)));
        }
        state::set(w.blocks(), rid, &ch)
    }

    /// 線の隣の線（網のつながり）
    fn wire_neighbors(&mut self, t: &Table, w: &mut dyn World, p: P, out: &mut Vec<P>) {
        let l = self.wire_links(t, w, p);
        for (i, f) in HORIZ.iter().copied().enumerate() {
            let q = side(p, f);
            if l[i].0 && t.kind(self.rget(w, q)).is_wire() {
                out.push(q);
            }
            if l[i].1 {
                out.push(side(q, 1));
            }
            if l[i].2 {
                out.push(side(q, 0));
            }
        }
    }

    // ---- 書く ----

    /// ブロックを置き換える（自分の変化。観察者・信号の源の遅れに知らせる）
    fn put(&mut self, t: &Table, w: &mut dyn World, p: P, rid: u32) {
        let old = w.get(p);
        if old == rid {
            return;
        }
        w.set(p, rid);
        self.stats.writes += 1;
        self.after_change(t, w, p, old, rid, true);
    }

    /// 変化のあと: 観察者・信号の源（遅れて見える）
    fn after_change(&mut self, t: &Table, w: &mut dyn World, p: P, old: u32, new: u32, internal: bool) {
        let now = self.now;
        // 観察者
        for f in 0..6u8 {
            let o = side(p, f);
            if let K::Observer { face, on } = t.kind(w.get(o)) {
                if face == opp(f) && !on && self.obs_pending.insert(o) {
                    // BDS の観察者は回路の計算と逆の（奇数の）tick にだけ動く: 変化から 2 tick 以上たった最初の奇数の tick
                    let at = now + 2;
                    self.task(at | 1, Task::ObsOn(o));
                }
            }
        }
        let (ko, kn) = (t.kind(old), t.kind(new));
        let src = |k: K| k.is_source() && !k.is_capacitor();
        if src(ko) || src(kn) {
            let e = self.pview.entry(p).or_insert_with(|| (old, VecDeque::new()));
            // 観察者の出力は次の eval（1 tick 後）から回路に見える。BDS 1.26.70.3（#1594 サトウキビの回収機。
            // ticket-ops/incident-1594-cane/runs/b-lev）: 観察者が入った次の tick に、粉と丸石を通したピストンが動き始める
            // （真後ろのピストンと同じ。observer_drives_piston_next_tick_and_retracts_after_4）。観察者は奇数の tick に入る/切れるので、
            // ほかの源と同じ 2 tick の遅れでは T+3 の eval まで見えず、粉を通すと BDS より 2 tick 遅かった
            // ピストンで動いて着いたオブザーバー（moving_block → 観察者）も同じ。着いた tick に消えた形・光った形の順で書くので、
            // 消えた形だけ 2 tick 遅れにすると列の先頭でつかえ、光った形は切れた形と同じ eval まで見えず、
            // スライムなどを通した先（リピーター・粉）へ一度も信号が届かなかった（#1610。BDS 1.26.70.3 は着いた次の tick に届く）
            let obs = matches!(ko, K::Observer { .. } | K::Moving) && matches!(kn, K::Observer { .. });
            e.1.push_back((if obs { now.saturating_sub(1) } else { now }, new));
        } else if !internal {
            self.touch(now + 2, p);
        }
        if !internal {
            // 線の形は次の tick に直す
            self.task(now + 1, Task::Shape(p));
        }
    }

    /// 外からの変化（プレイヤー・コマンド・ほかの仕組み）
    pub fn changed(&mut self, t: &Table, w: &mut dyn World, p: P, old: u32, new: u32, now: u64) {
        self.now = self.now.max(now);
        if old == new {
            // ブロックエンティティだけ変わった（入れ物の中身）: コンパレーターを見直す
            self.touch(self.now + 2, p);
            return;
        }
        if let K::Daylight { .. } = t.kind(new) {
            self.daylight.insert(p);
        }
        if self.burned.contains(&p) && !matches!(t.kind(new), K::Torch { .. }) {
            self.burned.remove(&p);
        }
        self.after_change(t, w, p, old, new, false);
        self.piston_lost(t, w, p, old, new);
    }

    // ---- tick ----

    pub fn tick(&mut self, t: &Table, w: &mut dyn World, now: u64) {
        self.now = now;
        self.work = 0;
        // 予約の仕事
        let due: Vec<u64> = self.tasks.range(..=now).map(|(k, _)| *k).collect();
        for k in due {
            for task in self.tasks.remove(&k).unwrap_or_default() {
                self.run_task(t, w, task);
            }
        }
        if now % 2 == 0 {
            self.eval(t, w);
        }
    }

    fn run_task(&mut self, t: &Table, w: &mut dyn World, task: Task) {
        let now = self.now;
        match task {
            Task::Shape(p) => {
                // 形は今のワールドで決める（信号の源の 2 tick の遅れは使わない。BDS は置いた次の tick に形を直す）
                let pv = std::mem::take(&mut self.pview);
                self.shape_around(t, w, p);
                for (q, v) in pv {
                    self.pview.entry(q).or_insert(v);
                }
            }
            Task::ObsOn(p) => {
                // 近くに誰もいない（動いていないチャンク）: 捨てずに 1 秒あとに見直す。BDS は動いていないチャンクの予約 tick を
                // 止めておき、また動き出したら続ける。前はここで予約を捨てていたので、観察者クロックが光る直前に人が離れると、
                // クロックが止まったまま残った（部品を置くなど隣を変えるまで動かない。12/18 #1521 Earth のクレーンゲーム）
                if !w.active(p) {
                    if matches!(t.kind(w.get(p)), K::Observer { on: false, .. }) {
                        self.task(now + 20, Task::ObsOn(p));
                    } else {
                        self.obs_pending.remove(&p);
                    }
                    return;
                }
                self.obs_pending.remove(&p);
                let r = w.get(p);
                if let K::Observer { on: false, .. } = t.kind(r) {
                    let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(true))]);
                    self.put(t, w, p, r2);
                    self.task(now + 2, Task::ObsOff(p));
                    if let K::Observer { face, .. } = t.kind(r) {
                        self.task(now + 1, Task::LampOn(side(p, opp(face))));
                        self.task(now + 1, Task::ObsPiston(side(p, opp(face)), p));
                    }
                }
            }
            Task::LampOn(p) => {
                let r = w.get(p);
                if let K::Lamp { lit: false } = t.kind(r) {
                    if let Some(r2) = state::rename(w.blocks(), r, "minecraft:lit_redstone_lamp") {
                        self.put(t, w, p, r2);
                    }
                    self.lamp_off.remove(&p);
                    self.front_off.remove(&p);
                } else if let K::Lamp { lit: true } = t.kind(r) {
                    self.lamp_off.remove(&p);
                    self.front_off.remove(&p);
                }
            }
            Task::LampOffFront(p) => {
                // 観察者が切れた次の tick から 4 tick 後に消す（まだ信号があれば消さない）
                if let K::Lamp { lit: true } = t.kind(w.get(p)) {
                    if !self.lamp_off.contains_key(&p) {
                        let at = now + 4;
                        self.lamp_off.insert(p, at);
                        self.front_off.insert(p);
                        self.task(at, Task::LampOff(p));
                    }
                }
            }
            Task::ObsOff(p) => {
                let r = w.get(p);
                if let K::Observer { on: true, face } = t.kind(r) {
                    let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(false))]);
                    self.put(t, w, p, r2);
                    self.task(now + 1, Task::LampOffFront(side(p, opp(face))));
                }
            }
            Task::LampOff(p) => {
                // 消すかは、その tick の回路を計算したあとで決める（同じ tick にまた入る観察者クロックなど）
                if self.lamp_off.get(&p) == Some(&now) {
                    self.lamp_due.push(p);
                }
            }
            Task::Piston(p) => self.piston_step(t, w, p),
            Task::Fire(p) => {
                let r = w.get(p);
                if let K::Dispenser { dropper, .. } = t.kind(r) {
                    let f = state::get_i(w.blocks(), r, "facing_direction").unwrap_or(0).clamp(0, 5) as u8;
                    w.fx(Fx::Dispense(p, f, dropper));
                }
            }
            Task::ObsPiston(p, obs) => {
                if matches!(t.kind(w.get(obs)), K::Observer { on: true, .. }) {
                    self.piston_obs(t, w, p, obs);
                }
            }
            Task::Plate(p) => self.plate_check(t, w, p),
            Task::Tnt(p) => w.fx(Fx::Explode(p)),
            Task::TargetOff(p) => {
                if self.target_on.get(&p).is_some_and(|x| x.1 <= now) {
                    self.target_on.remove(&p);
                    self.touch(now, p);
                }
            }
        }
    }

    /// 飛び道具が的ブロックに当たった: 強さ power を ticks の間出す（当たっている間に次が当たれば上書き）
    pub fn target_hit(&mut self, t: &Table, w: &mut dyn World, p: P, power: u8, ticks: u64, now: u64) {
        self.now = self.now.max(now);
        if !matches!(t.kind(w.get(p)), K::Target { .. }) || power == 0 {
            return;
        }
        let until = self.now + ticks;
        let old = self.target_on.insert(p, (power, until));
        if old.map(|x| x.0) != Some(power) {
            self.touch(self.now, p);
        }
        self.task(until, Task::TargetOff(p));
    }

    fn shape_around(&mut self, t: &Table, w: &mut dyn World, p: P) {
        let mut ps = vec![p];
        for f in 0..6u8 {
            ps.push(side(p, f));
        }
        for f in HORIZ {
            let q = side(p, f);
            ps.push(side(q, 1));
            ps.push(side(q, 0));
        }
        for q in ps {
            let r = w.get(q);
            if t.kind(r).is_wire() {
                let s = self.wire_shape(t, w, q, r);
                if s != r {
                    w.set(q, s);
                    self.stats.writes += 1;
                    // 形だけの変化も観察者は見る
                    self.after_change(t, w, q, r, s, true);
                }
            }
        }
    }

    /// まわりを調べる位置: p・6 方向・信号を通すブロックの先・斜め上下（線の段差）
    fn scan(&mut self, t: &Table, w: &mut dyn World, p: P, out: &mut Vec<(P, K)>) {
        let mut seen: [P; 48] = [[i32::MIN; 3]; 48];
        let mut n = 0;
        let mut add = |q: P, k: K, out: &mut Vec<(P, K)>| {
            if k == K::Other || seen[..n].contains(&q) {
                return;
            }
            if n < seen.len() {
                seen[n] = q;
                n += 1;
            }
            out.push((q, k));
        };
        let k0 = self.kind(t, w, p);
        add(p, k0, out);
        for f in 0..6u8 {
            let q = side(p, f);
            let r = self.rget(w, q);
            let k = t.kind(r);
            add(q, k, out);
            // ピストンに付けたたいまつ（ピストンが信号を受けると消える）は、伝導体に付けたたいまつと同じ時に計算し直す
            // （前はピストンの処理のあとに頼んでいて 4 tick 遅れた。BDS 1.26.70.3: 源を置いてから 2 tick 目に消える。gt-ops/OpTo）
            if let K::Piston { .. } = k {
                for g in 0..6u8 {
                    let s = side(q, g);
                    if let ks @ K::Torch { att, .. } = self.kind(t, w, s) {
                        if att == opp(g) {
                            add(s, ks, out);
                        }
                    }
                }
            }
            if t.conductor(r) {
                for g in 0..6u8 {
                    if g == opp(f) {
                        continue;
                    }
                    let s = side(q, g);
                    let ks = self.kind(t, w, s);
                    add(s, ks, out);
                }
            }
            if f >= 2 {
                for g in [0u8, 1] {
                    let s = side(q, g);
                    let ks = self.kind(t, w, s);
                    if ks.is_wire() {
                        add(s, ks, out);
                    }
                }
            }
        }
    }

    /// 部品の変化で影響を受ける位置（線・キャパシタ・受ける部品）を集める
    fn affected(&mut self, t: &Table, w: &mut dyn World, p: P, wires: &mut Vec<P>, caps: &mut HashSet<P>, cons: &mut HashSet<P>) {
        let mut v = vec![];
        self.scan(t, w, p, &mut v);
        for (q, k) in v {
            if q == p {
                continue;
            }
            if k.is_wire() {
                wires.push(q);
            } else if k.is_capacitor() {
                caps.insert(q);
            } else if k.is_consumer() {
                cons.insert(q);
                if let K::Door { upper, .. } = k {
                    cons.insert(side(q, if upper { 0 } else { 1 }));
                }
            }
        }
    }

    fn eval(&mut self, t: &Table, w: &mut dyn World) {
        let now = self.now;
        self.stats.evals += 1;
        // 0) 信号の源の遅れを進める
        let mut touched: Vec<P> = vec![];
        if !self.pview.is_empty() {
            let mut done = vec![];
            for (p, (seen, q)) in self.pview.iter_mut() {
                let mut moved = false;
                while let Some(&(tt, r)) = q.front() {
                    if tt + 2 > now {
                        break;
                    }
                    *seen = r;
                    q.pop_front();
                    moved = true;
                }
                if moved {
                    touched.push(*p);
                }
                if q.is_empty() {
                    done.push(*p);
                }
            }
            for p in done {
                self.pview.remove(&p);
            }
        }
        let due: Vec<u64> = self.touch_at.range(..=now).map(|(k, _)| *k).collect();
        for k in due {
            touched.extend(self.touch_at.remove(&k).unwrap_or_default());
        }
        let mut caps: HashSet<P> = std::mem::take(&mut self.caps_next);
        let mut cons: HashSet<P> = HashSet::default();
        let mut seeds: Vec<P> = vec![];
        // リピーターの予約
        let rep: Vec<P> = self.rep_due.iter().filter(|(_, d)| **d <= now).map(|(p, _)| *p).collect();
        caps.extend(rep);
        // a) 触った位置のまわり
        touched.sort_unstable();
        touched.dedup();
        let mut deferred = vec![];
        for (i, &p) in touched.iter().enumerate() {
            if self.work >= MAX_WORK {
                deferred.extend_from_slice(&touched[i..]);
                break;
            }
            if !w.active(p) {
                // 近くに誰もいない: 1 秒あとに見直す
                self.touch_at.entry(now + 20).or_default().push(p);
                continue;
            }
            self.work += 1;
            if self.burned.contains(&p) {
                // 焼き切れたたいまつは、まわりが変わると戻る
            }
            let mut v = vec![];
            self.scan(t, w, p, &mut v);
            for (q, k) in v {
                match k {
                    K::Wire { .. } => seeds.push(q),
                    _ if k.is_capacitor() => {
                        if let K::Torch { .. } = k {
                            if q != p && self.burned.remove(&q) {
                                self.torch_offs.remove(&q);
                            }
                        }
                        caps.insert(q);
                    }
                    _ if k.is_consumer() => {
                        cons.insert(q);
                        if let K::Door { upper, .. } = k {
                            cons.insert(side(q, if upper { 0 } else { 1 }));
                        }
                    }
                    K::Daylight { .. } => {
                        self.daylight.insert(q);
                    }
                    _ => {}
                }
            }
        }
        if !deferred.is_empty() {
            self.overflow.push((deferred[0], deferred.len()));
            self.touch_at.entry(now + 2).or_default().extend(deferred);
        }
        // 網（信号の源は今の見え方、キャパシタは前の eval の値）
        let changed = self.nets(t, w, &seeds, false);
        let mut seeds2 = vec![];
        let mut caps_later = HashSet::default();
        for p in changed {
            self.affected(t, w, p, &mut seeds2, &mut caps, &mut cons);
        }
        seeds2.clear();
        // c) キャパシタ（全部の新しい値を決めてから書く）
        let mut plan: Vec<(P, u32, u32)> = vec![];
        // 強さだけ変わったコンパレーター（点いたまま 15→2 など）
        let mut strength: Vec<P> = vec![];
        let mut caps: Vec<P> = caps.into_iter().collect();
        caps.sort_unstable();
        for p in caps {
            if self.work >= MAX_WORK {
                self.caps_next.insert(p);
                continue;
            }
            if !w.active(p) {
                if self.rep_due.contains_key(&p) {
                    self.rep_due.insert(p, now + 20);
                }
                self.caps_next.insert(p);
                continue;
            }
            self.stats.caps += 1;
            self.work += 1;
            let before = self.comp_out.get(&p).copied();
            if let Some(r2) = self.cap_eval(t, w, p) {
                plan.push((p, w.get(p), r2));
            } else if self.comp_out.get(&p).copied() != before && matches!(t.kind(w.get(p)), K::Comparator { .. }) {
                strength.push(p);
            }
        }
        for &(p, old, new) in &plan {
            if w.get(p) != old {
                continue;
            }
            self.put(t, w, p, new);
            if let K::Torch { lit: false, .. } = t.kind(new) {
                self.torch_offs.entry(p).or_default().push(now);
            }
            // 影響: 線は同じ eval で（受ける部品のため）、キャパシタは次の eval
            let mut c2 = HashSet::default();
            self.affected(t, w, p, &mut seeds2, &mut c2, &mut cons);
            // 出力の先のブロックの向こう
            let k = t.kind(new);
            let fronts: Vec<u8> = match k {
                K::Repeater { inp, .. } | K::Comparator { inp, .. } => vec![opp(inp)],
                K::Torch { .. } => vec![1],
                _ => vec![],
            };
            for f in fronts {
                let q = side(p, f);
                if t.conductor(w.get(q)) {
                    self.affected(t, w, q, &mut seeds2, &mut c2, &mut cons);
                }
            }
            c2.remove(&p);
            caps_later.extend(c2);
        }
        // 強さだけ変わったコンパレーターも、点いた/消えたときと同じ eval で先の線へ伝える。
        // BDS 1.26.70.3（#1594 サトウキビの回収機の引き算クロック。ticket-ops/incident-1594-cane/runs/b-lev）: レバーを入れて
        // コンパレーターが点いた tick に先のディスペンサーが triggered、次の eval（2 tick 後）に切れ、以後 2 tick ごと。
        // 前は次の eval に回していた（caps_touch_front）ので、最初の 1 回だけ 4 tick 入ったままになり、骨粉の tick がずれた
        for p in strength {
            let k = t.kind(w.get(p));
            let mut c2 = HashSet::default();
            self.affected(t, w, p, &mut seeds2, &mut c2, &mut cons);
            if let K::Comparator { inp, .. } = k {
                let q = side(p, opp(inp));
                if t.conductor(w.get(q)) {
                    self.affected(t, w, q, &mut seeds2, &mut c2, &mut cons);
                }
            }
            c2.remove(&p);
            caps_later.extend(c2);
        }
        // d) キャパシタの変化を線へ
        let changed = self.nets(t, w, &seeds2, true);
        let mut dummy = vec![];
        for p in changed {
            self.affected(t, w, p, &mut dummy, &mut caps_later, &mut cons);
        }
        self.caps_next.extend(caps_later);
        // e) 受ける部品
        let mut cons: Vec<P> = cons.into_iter().collect();
        cons.sort_unstable();
        for p in cons {
            self.stats.cons += 1;
            self.work += 1;
            self.consume(t, w, p);
        }
        // f) 信号が切れて 2 rt たったランプ
        for p in std::mem::take(&mut self.lamp_due) {
            if self.lamp_off.get(&p) != Some(&now) {
                continue;
            }
            self.lamp_off.remove(&p);
            self.front_off.remove(&p);
            let r = w.get(p);
            if let K::Lamp { lit: true } = t.kind(r) {
                if self.power_at(t, w, p, None) == 0 {
                    if let Some(r2) = state::rename(w.blocks(), r, "minecraft:redstone_lamp") {
                        self.put(t, w, p, r2);
                    }
                }
            }
        }
    }

    /// 網を計算して書く。変わった線を返す。
    fn nets(&mut self, t: &Table, w: &mut dyn World, seeds: &[P], late: bool) -> Vec<P> {
        let mut done: HashSet<P> = HashSet::default();
        let mut changed = vec![];
        for &s in seeds {
            if done.contains(&s) || !t.kind(w.get(s)).is_wire() {
                continue;
            }
            // つながった線を集める
            let mut idx: HashMap<P, usize> = HashMap::default();
            let mut list: Vec<P> = vec![s];
            let mut adj: Vec<Vec<usize>> = vec![vec![]];
            idx.insert(s, 0);
            let mut i = 0;
            let mut nb = vec![];
            while i < list.len() {
                let p = list[i];
                nb.clear();
                self.wire_neighbors(t, w, p, &mut nb);
                for &q in &nb {
                    let j = match idx.get(&q) {
                        Some(&j) => j,
                        None => {
                            if list.len() >= MAX_NET || !t.kind(w.get(q)).is_wire() {
                                continue;
                            }
                            idx.insert(q, list.len());
                            list.push(q);
                            adj.push(vec![]);
                            list.len() - 1
                        }
                    };
                    if !adj[i].contains(&j) {
                        adj[i].push(j);
                    }
                    if !adj[j].contains(&i) {
                        adj[j].push(i);
                    }
                }
                i += 1;
            }
            self.stats.wires += list.len() as u64;
            self.work += list.len();
            // 線以外からの入力
            let mut pw: Vec<u8> = list.iter().map(|&p| self.wire_base(t, w, p)).collect();
            // 強い順に広げる
            let mut buckets: Vec<Vec<usize>> = vec![vec![]; 16];
            for (k, &v) in pw.iter().enumerate() {
                if v > 1 {
                    buckets[v as usize].push(k);
                }
            }
            for lvl in (2..=15usize).rev() {
                let b = std::mem::take(&mut buckets[lvl]);
                for k in b {
                    if pw[k] as usize != lvl {
                        continue;
                    }
                    for &j in &adj[k] {
                        let nv = (lvl - 1) as u8;
                        if pw[j] < nv {
                            pw[j] = nv;
                            if nv > 1 {
                                buckets[nv as usize].push(j);
                            }
                        }
                    }
                }
            }
            for (k, &p) in list.iter().enumerate() {
                done.insert(p);
                let r = w.get(p);
                if let K::Wire { power } = t.kind(r) {
                    if power != pw[k] {
                        let r2 = state::set(w.blocks(), r, &[("redstone_signal", V::I(pw[k] as i32))]);
                        if late {
                            w.set_late(p, r2);
                            self.stats.writes += 1;
                            self.after_change(t, w, p, r, r2, true);
                        } else {
                            self.put(t, w, p, r2);
                        }
                        changed.push(p);
                    }
                }
            }
        }
        changed
    }

    // ---- キャパシタ ----

    /// 入力側から来る信号（リピーター・コンパレーターの後ろ）
    fn back_input(&mut self, t: &Table, w: &mut dyn World, p: P, inp: u8) -> u8 {
        let q = side(p, inp);
        let r = self.rget(w, q);
        let k = t.kind(r);
        self.comp_known(w, q, k);
        match k {
            K::Wire { power } => power,
            _ if k.is_source() || k.is_capacitor() => {
                let o = self.out_toward(q, k, opp(inp));
                if o < 15 && t.conductor(r) {
                    o.max(self.held(t, w, q))
                } else {
                    o
                }
            }
            _ if jukebox_on(t, r, q) => 15,
            _ if t.conductor(r) => self.held(t, w, q),
            _ => 0,
        }
    }

    /// 横から入る信号（リピーターのロック・コンパレーターの横）
    fn side_input(&mut self, t: &Table, w: &mut dyn World, p: P, inp: u8, only_diodes: bool) -> u8 {
        let mut m = 0;
        for f in HORIZ {
            if f == inp || f == opp(inp) {
                continue;
            }
            let q = side(p, f);
            let k = self.kind(t, w, q);
            let v = match k {
                K::Repeater { on: true, inp: qi, .. } if qi == f => 15,
                K::Comparator { inp: qi, .. } if qi == f => self.out_toward(q, k, opp(f)),
                K::Wire { power } if !only_diodes => power,
                K::RsBlock if !only_diodes => 15,
                _ => 0,
            };
            m = m.max(v);
        }
        m
    }

    /// 中身の量から強さ
    /// 棚: 信号を受けると powered_bit が立ち、同じ向きの通電した隣とつながる（3 つまで。powered_shelf_type = 0 単独・1 右端・2 中・
    /// 3 左端。左右は正面から見た向き）。BDS 1.26.70.3 で測った決まり:
    /// - 入るとき: 左右とも単独なら中になる。そうでなければ左（単独か 2 つ組の右端）へ付く。左が無理なら右（単独か 2 つ組の左端）へ。
    /// - 切れるとき・隣が無くなったとき: 残った側が縮む（中 → 端・端 → 単独）。あとから付け直すことはない。
    fn shelf(&mut self, t: &Table, w: &mut dyn World, p: P, r: u32, on: bool, pw: bool) {
        let Some((_, f, _, _)) = shelf_info(w, p) else { return };
        let (lp, rp) = shelf_sides(p, f);
        if pw && !on {
            let (l, rr) = (shelf_link(w, lp, f), shelf_link(w, rp, f));
            let l_single = l.is_some_and(|x| x.1 == 0);
            let r_single = rr.is_some_and(|x| x.1 == 0);
            // 2 つ組の端か（3 つ組の端なら、その向こうは中）
            let l_pair = l.is_some_and(|x| x.1 == 1) && shelf_link(w, shelf_sides(lp, f).0, f).is_some_and(|x| x.1 == 3);
            let r_pair = rr.is_some_and(|x| x.1 == 3) && shelf_link(w, shelf_sides(rp, f).1, f).is_some_and(|x| x.1 == 1);
            let ty = if l_single && r_single {
                self.shelf_set(t, w, lp, l.unwrap().0, true, 3);
                self.shelf_set(t, w, rp, rr.unwrap().0, true, 1);
                2
            } else if l_single || l_pair {
                self.shelf_set(t, w, lp, l.unwrap().0, true, if l_single { 3 } else { 2 });
                1
            } else if r_single || r_pair {
                self.shelf_set(t, w, rp, rr.unwrap().0, true, if r_single { 1 } else { 2 });
                3
            } else {
                0
            };
            self.shelf_set(t, w, p, r, true, ty);
            w.fx(Fx::Sound("activate", p, -1));
        } else if !pw && on {
            self.shelf_set(t, w, p, r, false, 0);
            w.fx(Fx::Sound("deactivate", p, -1));
            self.shelf_shrink(t, w, lp);
            self.shelf_shrink(t, w, rp);
        } else if on {
            self.shelf_shrink(t, w, p);
        }
    }

    /// つながる相手がいなくなった棚を縮める
    fn shelf_shrink(&mut self, t: &Table, w: &mut dyn World, q: P) {
        let Some((r, f, on, ty)) = shelf_info(w, q) else { return };
        if !on || ty == 0 {
            return;
        }
        let (lp, rp) = shelf_sides(q, f);
        let has_l = shelf_link(w, lp, f).is_some_and(|x| matches!(x.1, 2 | 3));
        let has_r = shelf_link(w, rp, f).is_some_and(|x| matches!(x.1, 1 | 2));
        let want = match (ty, has_l, has_r) {
            (1, true, _) => 1,
            (3, _, true) => 3,
            (2, true, true) => 2,
            (2, true, false) => 1,
            (2, false, true) => 3,
            _ => 0,
        };
        self.shelf_set(t, w, q, r, true, want);
    }

    fn shelf_set(&mut self, t: &Table, w: &mut dyn World, q: P, r: u32, on: bool, ty: i32) {
        let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(on)), ("powered_shelf_type", V::I(ty))]);
        if r2 == r {
            return;
        }
        self.put(t, w, q, r2);
        // BDS は、変わった棚のブロックエンティティも送り直す
        let mut be = w.be(q).unwrap_or_default();
        if be.str("id") != Some("Shelf") {
            be = Compound::new();
            be.insert("id", Value::String("Shelf".into()));
        }
        be.insert("x", Value::Int(q[0]));
        be.insert("y", Value::Int(q[1]));
        be.insert("z", Value::Int(q[2]));
        w.fx(Fx::Be(q, be));
    }

    fn measure(&mut self, t: &Table, w: &mut dyn World, q: P, r: u32) -> Option<u8> {
        if t.flags(r) & MEASURABLE == 0 {
            return None;
        }
        let b = w.blocks();
        let n = state::short(b, r).to_string();
        let gi = |k: &str| state::get_i(b, r, k).unwrap_or(0);
        Some(match n.as_str() {
            "cauldron" => ((gi("fill_level") + 1) / 2).clamp(0, 3) as u8,
            "composter" => gi("composter_fill_level").clamp(0, 8) as u8,
            "cake" => ((7 - gi("bite_counter")) * 2).clamp(0, 14) as u8,
            _ if n.ends_with("candle_cake") => 14,
            "end_portal_frame" => {
                if gi("end_portal_eye_bit") != 0 {
                    15
                } else {
                    0
                }
            }
            "respawn_anchor" => [0u8, 3, 7, 11, 15][gi("respawn_anchor_charge").clamp(0, 4) as usize],
            // 銅の電球: 光っていれば 15（minecraft.wiki Copper Bulb・BDS 1.26.70.3 の #1521 クレーンゲームで、
            // コンクリート越しに電球を読むコンパレーターが電球の切り替えで消える／点くのを確かめた）
            _ if n.ends_with("copper_bulb") => {
                if gi("lit") != 0 {
                    15
                } else {
                    0
                }
            }
            "beehive" | "bee_nest" => gi("honey_level").clamp(0, 5) as u8,
            // 額縁: 物があれば回した向き（0〜7）+ 1
            "frame" | "glow_frame" => {
                let Some(be) = w.be(q) else { return Some(0) };
                if be.compound("Item").is_none_or(|i| i.str("Name").is_none_or(|n| n.is_empty() || n == "minecraft:air")) {
                    0
                } else {
                    let rot = match be.get("ItemRotation") {
                        Some(Value::Float(f)) => *f as i32,
                        Some(Value::Byte(b)) => *b as i32 * 45,
                        _ => 0,
                    };
                    ((rot / 45).rem_euclid(8) + 1) as u8
                }
            }
            // 棚: 物の入っている場所のビット（左 1・中 2・右 4。数は関係ない。BDS 1.26.70.3 で 8 通りを測った）
            _ if n.ends_with("_shelf") => {
                let Some(be) = w.be(q) else { return Some(0) };
                let mut v = 0u8;
                if let Some(Value::List(_, items)) = be.get("Items") {
                    for (i, it) in items.iter().take(3).enumerate() {
                        if let Value::Compound(c) = it {
                            if c.int("Count").unwrap_or(0) > 0 && c.str("Name").is_some_and(|n| !n.is_empty()) {
                                v |= 1 << i;
                            }
                        }
                    }
                }
                v
            }
            // 書見台: 開いているページの位置（blocks/lectern.rs）
            "lectern" => {
                let Some(be) = w.be(q) else { return Some(0) };
                crate::game::blocks::lectern::signal(&be)
            }
            // 銅のゴーレムの像: ポーズごとに 1〜4（立ち 1 は BDS 1.26.70.3 12/22・bp/Tickcp。座り 2・走り 3・星 4 は minecraft.wiki「Copper Golem Statue」）
            _ if n.ends_with("copper_golem_statue") => (w.be(q).and_then(|b| b.int("Pose")).unwrap_or(0).clamp(0, 3) + 1) as u8,
            // ジュークボックス: 入っているレコードごとの強さ
            "jukebox" => {
                let Some(be) = w.be(q) else { return Some(0) };
                let n = be.compound("RecordItem").and_then(|i| i.str("Name")).unwrap_or("");
                disc_signal(n)
            }
            // クラフター: 物が入っているか止めてある場所の数
            "crafter" => {
                let Some(be) = w.be(q) else { return Some(0) };
                let dis = be.int("disabled_slots").unwrap_or(0) as u16;
                let mut used = [false; 9];
                if let Some(Value::List(_, items)) = be.get("Items") {
                    for it in items {
                        if let Value::Compound(c) = it {
                            let s = c.int("Slot").unwrap_or(-1);
                            if (0..9).contains(&s) && c.int("Count").unwrap_or(0) > 0 {
                                used[s as usize] = true;
                            }
                        }
                    }
                }
                (0..9).filter(|&i| used[i] || dis & (1 << i) != 0).count() as u8
            }
            _ => {
                let size = container_slots(&n);
                let Some(be) = w.be(q) else { return Some(0) };
                let Some(Value::List(_, items)) = be.get("Items") else { return Some(0) };
                if size == 0 {
                    return Some(if items.is_empty() { 0 } else { 15 });
                }
                let mut sum = 0f32;
                let mut any = false;
                for it in items {
                    let Value::Compound(c) = it else { continue };
                    let cnt = c.int("Count").unwrap_or(0) as f32;
                    if cnt <= 0.0 {
                        continue;
                    }
                    any = true;
                    let name = c.str("Name").unwrap_or("");
                    let max = w.max_stack(name).max(1) as f32;
                    sum += cnt / max;
                }
                if !any {
                    0
                } else {
                    // 醸造台は 5 か所とも満タンでも 14（BDS 1.26.70.3 12/22・bp/Tickcp。1 か所 3・4 か所 12・ビン 3 本 9 は式のとおり）
                    let top = if n == "brewing_stand" { 14.0 } else { 15.0 };
                    (1.0 + sum / size as f32 * 14.0).floor().min(top) as u8
                }
            }
        })
    }

    fn comparator_back(&mut self, t: &Table, w: &mut dyn World, p: P, inp: u8) -> u8 {
        let q = side(p, inp);
        let r = self.rget(w, q);
        if let Some(v) = self.measure(t, w, q, r) {
            return v;
        }
        let v = self.back_input(t, w, p, inp);
        if v < 15 && t.conductor(r) {
            let q2 = side(q, inp);
            let r2 = self.rget(w, q2);
            if let Some(m) = self.measure(t, w, q2, r2) {
                return m;
            }
        }
        v
    }

    /// キャパシタの次の状態（変わるなら）
    fn cap_eval(&mut self, t: &Table, w: &mut dyn World, p: P) -> Option<u32> {
        let now = self.now;
        let r = w.get(p);
        let k = t.kind(r);
        match k {
            K::Repeater { on, inp, delay } => {
                let locked = self.side_input(t, w, p, inp, true) > 0;
                let res = 'e: {
                    let input = self.back_input(t, w, p, inp) > 0;
                    let mut out = on;
                    if let Some(&d) = self.rep_due.get(&p) {
                        if d <= now {
                            self.rep_due.remove(&p);
                            if !locked {
                                out = !on;
                            }
                        } else {
                            break 'e None;
                        }
                    }
                    if locked {
                        self.rep_due.remove(&p);
                        break 'e (out != on).then(|| self.rep_state(w, r, out));
                    }
                    if input != out {
                        let d = delay as u64;
                        let mut at = now + 2 * (d - 1);
                        if out {
                            // 入ってから最低でも遅延の間は入れたまま
                            let since = if out != on { now } else { self.rep_on_since.get(&p).copied().unwrap_or(0) };
                            at = at.max(since + 2 * d);
                        }
                        if at <= now && out == on {
                            out = input;
                        } else {
                            self.rep_due.insert(p, at);
                        }
                    }
                    if out != on {
                        if out {
                            self.rep_on_since.insert(p, now);
                        } else {
                            self.rep_on_since.remove(&p);
                        }
                        break 'e Some(self.rep_state(w, r, out));
                    }
                    None
                };
                // 横から止められているか（locked。26.70 で増えた状態。見た目の横棒）も合わせる
                let fixed = state::set(w.blocks(), res.unwrap_or(r), &[("locked", V::B(locked))]);
                (fixed != r).then_some(fixed)
            }
            K::Comparator { on, inp, sub } => {
                self.comp_known(w, p, k);
                let back = self.comparator_back(t, w, p, inp);
                let side_v = self.side_input(t, w, p, inp, false);
                let o = if sub {
                    back.saturating_sub(side_v)
                } else if back >= side_v {
                    back
                } else {
                    0
                };
                if o == 0 {
                    self.comp_out.remove(&p);
                } else {
                    self.comp_out.insert(p, o);
                }
                let lit = o > 0;
                if lit != on {
                    let name = if lit { "minecraft:powered_comparator" } else { "minecraft:unpowered_comparator" };
                    let r2 = state::rename(w.blocks(), r, name).unwrap_or(r);
                    return Some(state::set(w.blocks(), r2, &[("output_lit_bit", V::B(lit))]));
                }
                // 強さだけ変わったときは eval の c) が同じ eval で先へ伝える
                None
            }
            K::Torch { lit, att } => {
                if self.burned.contains(&p) {
                    return None;
                }
                let q = side(p, att);
                let rq = self.rget(w, q);
                let kq = t.kind(rq);
                self.comp_known(w, q, kq);
                let powered = if kq.is_source() || kq.is_capacitor() {
                    self.out_toward(q, kq, opp(att)) > 0 || (t.conductor(rq) && (self.strong_into(t, w, q) > 0 || self.weak_into(t, w, q) > 0))
                } else if jukebox_on(t, rq, q) {
                    true
                } else if let K::Piston { face, .. } = kq {
                    // ピストン（粘着も）は、自分が伸びる信号を受けていれば、付けたたいまつを消す。頭の面からの信号では伸びないので消えない。
                    // ランプ・発射装置・音符ブロックなどは石と同じ（弱い信号を渡す隣だけでは消えない）
                    // （BDS 1.26.70.3・12/23: gt-ops/OpTo。横・上のたいまつ × レッドストーンブロック・線・レバー・反復装置。#1610）
                    self.power_at(t, w, q, Some(face)) > 0
                } else if t.conductor(rq) {
                    self.strong_into(t, w, q) > 0 || self.weak_into(t, w, q) > 0
                } else {
                    false
                };
                let want = !powered;
                if want == lit {
                    return None;
                }
                if want {
                    // 焼き切れ: 60 tick に 8 回消えたら点かない
                    let offs = self.torch_offs.entry(p).or_default();
                    offs.retain(|&x| x + 60 > now);
                    if offs.len() >= 8 {
                        self.burned.insert(p);
                        // BDS は fizz（位置はブロックの角）
                        w.fx(Fx::Sound("fizz", p, 0));
                        return None;
                    }
                }
                let name = if want { "minecraft:redstone_torch" } else { "minecraft:unlit_redstone_torch" };
                state::rename(w.blocks(), r, name)
            }
            _ => None,
        }
    }

    fn rep_state(&self, w: &mut dyn World, r: u32, on: bool) -> u32 {
        let name = if on { "minecraft:powered_repeater" } else { "minecraft:unpowered_repeater" };
        state::rename(w.blocks(), r, name).unwrap_or(r)
    }

    // ---- 受ける部品 ----

    /// 受ける部品が信号を受けているか（最後に見たとき。ticking/dripleaf.rs から）
    pub fn is_powered(&self, p: P) -> bool {
        self.cons_pow.get(&p).copied().unwrap_or(false)
    }

    fn edge(&mut self, p: P, powered: bool) -> Option<bool> {
        let prev = self.cons_pow.get(&p).copied().unwrap_or(false);
        if powered {
            self.cons_pow.insert(p, true);
        } else {
            self.cons_pow.remove(&p);
        }
        (prev != powered).then_some(powered)
    }

    fn consume(&mut self, t: &Table, w: &mut dyn World, p: P) {
        let now = self.now;
        let r = w.get(p);
        let k = t.kind(r);
        match k {
            K::Lamp { lit } => {
                let on = self.power_at(t, w, p, None) > 0;
                if on {
                    // 観察者が切れて決めた消灯は、回路から見える観察者の遅れでは取り消さない（消すときにもう一度信号を見る）
                    if !self.front_off.contains(&p) {
                        self.lamp_off.remove(&p);
                    }
                    if !lit {
                        if let Some(r2) = state::rename(w.blocks(), r, "minecraft:lit_redstone_lamp") {
                            self.put(t, w, p, r2);
                        }
                    }
                } else if lit && !self.lamp_off.contains_key(&p) {
                    self.lamp_off.insert(p, now + 4);
                    self.task(now + 4, Task::LampOff(p));
                }
            }
            K::Door { open, upper } => {
                let other = side(p, if upper { 0 } else { 1 });
                let on = self.power_at(t, w, p, None) > 0 || (t.kind(w.get(other)).eq_door() && self.power_at(t, w, other, None) > 0);
                let key = if upper { other } else { p };
                if let Some(e) = self.edge(key, on) {
                    if e != open {
                        let r2 = state::set(w.blocks(), r, &[("open_bit", V::B(e))]);
                        self.put(t, w, p, r2);
                        let ro = w.get(other);
                        if t.kind(ro).eq_door() {
                            let ro2 = state::set(w.blocks(), ro, &[("open_bit", V::B(e))]);
                            self.put(t, w, other, ro2);
                        }
                        w.fx(Fx::Sound(if e { "door.open" } else { "door.close" }, p, r as i32));
                    }
                }
            }
            K::Trapdoor { open } | K::Gate { open } => {
                let on = self.power_at(t, w, p, None) > 0;
                if let Some(e) = self.edge(p, on) {
                    if e != open {
                        let r2 = state::set(w.blocks(), r, &[("open_bit", V::B(e))]);
                        self.put(t, w, p, r2);
                        let s = match (matches!(k, K::Gate { .. }), e) {
                            (true, true) => "fence_gate.open",
                            (true, false) => "fence_gate.close",
                            (false, true) => "trapdoor.open",
                            (false, false) => "trapdoor.close",
                        };
                        w.fx(Fx::Sound(s, p, r as i32));
                    }
                }
            }
            K::Note => {
                let on = self.power_at(t, w, p, None) > 0;
                if self.edge(p, on) == Some(true) {
                    // 上に頭があればその声（プレイヤーの頭は鳴らない）。ほかは上がふさがっていると鳴らない
                    let up = w.get(side(p, 1));
                    if let Some(h) = head_above(state::short(w.blocks(), up)) {
                        if let Some(inst) = h {
                            let pitch = w.be(p).and_then(|b| b.int("note")).unwrap_or(0) as i32;
                            w.fx(Fx::Head(p, inst, pitch));
                        }
                    } else if w.get(side(p, 1)) == t.air {
                        let below = w.get(side(p, 0));
                        let inst = instrument(state::short(w.blocks(), below));
                        let pitch = w.be(p).and_then(|b| b.int("note")).unwrap_or(0) as i32;
                        w.fx(Fx::Note(p, inst, pitch));
                    }
                }
            }
            K::Tnt => {
                // tntexplodes が false なら火はつかない（ブロックを消す前に止める。BDS と同じ）
                if w.tnt_ignites() && self.power_at(t, w, p, None) > 0 {
                    self.put(t, w, p, t.air);
                    // 爆発は火のついた TNT のエンティティが自分でする（mobs/tnt.rs）
                    w.fx(Fx::Tnt(p));
                }
            }
            K::Rail { .. } => self.rails(t, w, p),
            K::PlainRail => {
                // 普通のレール: 信号が変わったら T 字の向きを決め直す（blocks/rail.rs の on_power）
                let on = self.power_at(t, w, p, None) > 0;
                if self.edge(p, on).is_some() {
                    let ch = crate::game::blocks::rail::on_power(&mut RsRail(w), p, on);
                    for (q, r2) in ch {
                        self.put(t, w, q, r2);
                    }
                }
            }
            K::Hopper { locked } => {
                let on = self.power_at(t, w, p, None) > 0;
                if on != locked {
                    let r2 = state::set(w.blocks(), r, &[("toggle_bit", V::B(on))]);
                    self.put(t, w, p, r2);
                }
            }
            K::Dispenser { on, dropper } => {
                let pw = self.power_at(t, w, p, None) > 0;
                if pw != on {
                    let r2 = state::set(w.blocks(), r, &[("triggered_bit", V::B(pw))]);
                    self.put(t, w, p, r2);
                    if pw {
                        // BDS: ドロッパーは triggered_bit が立ってから 4 tick 後に出す（12/8 撮影）。
                        // ディスペンサーは 3 tick 後（12/21 BDS 1.26.70.3 #1594 サトウキビの回収機で撮った。triggered_bit=1 の
                        // ブロック更新が 0・4・8…tick、骨粉の LevelEvent 2005 が 3・11・15・23・27 tick。ticket-ops/incident-1594-cane/runs/b-lev）。
                        // 前は 4 tick で、骨粉で伸びるのが観察者の切れと同じ tick になり、刈り取り機が止まったり周期が 8 tick になったりした
                        let now = self.now;
                        self.task(now + if dropper { 4 } else { 3 }, Task::Fire(p));
                    }
                }
            }
            K::CmdBlock => {
                // コマンドブロックは自分の信号の状態を持っている（同じなら何もしない）ので、毎回知らせる
                let on = self.power_at(t, w, p, None) > 0;
                w.fx(Fx::Cmd(p, on));
            }
            K::Bulb { lit, powered } => {
                let on = self.power_at(t, w, p, None) > 0;
                if on != powered {
                    let nl = if on { !lit } else { lit };
                    let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(on)), ("lit", V::B(nl))]);
                    self.put(t, w, p, r2);
                    if nl != lit {
                        w.fx(Fx::Sound(if nl { "copper_bulb.turn_on" } else { "copper_bulb.turn_off" }, p, 0));
                        // 光り方が変わった: 電球を読むコンパレーター（隣・固いブロック越し）を見直す。
                        // put は回路の中の変化なので touch しない（前はここで誰も見直さず、コンパレーターが止まったままだった）
                        let now = self.now;
                        self.touch(now + 2, p);
                    }
                }
            }
            K::Shelf { on } => {
                let pw = self.power_at(t, w, p, None) > 0;
                self.shelf(t, w, p, r, on, pw);
            }
            K::Bell => {
                let on = self.power_at(t, w, p, None) > 0;
                if self.edge(p, on) == Some(true) {
                    w.fx(Fx::Bell(p));
                }
            }
            // 大きなドリップリーフ: 信号を受けている間は傾かない。傾いていれば元に戻る（Java の BigDripleafBlock.neighborChanged。
            // minecraft.wiki「Big Dripleaf」: Powering the leaf prevents it from tilting）。傾き始めの判定は ticking/dripleaf.rs が is_powered で見る
            K::Dripleaf => {
                let on = self.power_at(t, w, p, None) > 0;
                self.edge(p, on);
                if on && state::get_s(w.blocks(), r, "big_dripleaf_tilt").is_some_and(|x| x != "none") {
                    let r2 = state::set(w.blocks(), r, &[("big_dripleaf_tilt", V::S("none"))]);
                    self.put(t, w, p, r2);
                    w.fx(Fx::Sound("tilt_up.big_dripleaf", p, -1));
                }
            }
            K::Piston { sticky, face } => {
                // 付けたたいまつは、ピストンが信号を受けている間は消える（下の K::Torch）。ピストンは伝導体ではなく、信号の変わりが
                // たいまつまで届かないので、ここで計算し直しを頼む
                let on = self.power_at(t, w, p, Some(face)) > 0;
                for f in 0..6u8 {
                    let q = side(p, f);
                    if matches!(t.kind(w.get(q)), K::Torch { lit, att } if att == opp(f) && lit == on) {
                        self.caps_next.insert(q);
                    }
                }
                self.piston_power(t, w, p, sticky, face)
            }
            K::Skull => {
                // BDS 1.26.70.3: 信号が入ると DoingAnimation=1・MouthTickCount=2、切れると 0 とそれまでの tick を
                // BlockActorData で送り直す（口の動きはクライアントが描く）
                let on = self.power_at(t, w, p, None) > 0;
                if let Some(e) = self.edge(p, on) {
                    let mut be = w.be(p).unwrap_or_default();
                    if be.str("id") != Some("Skull") {
                        be = Compound::new();
                        be.insert("id", Value::String("Skull".into()));
                        be.insert("SkullType", Value::Byte(-1));
                        be.insert("Rotation", Value::Float(0.0));
                    }
                    let n = if e {
                        self.mouth_since.insert(p, now);
                        2
                    } else {
                        match self.mouth_since.remove(&p) {
                            Some(s) => 2 + now.saturating_sub(s) as i32,
                            None => be.int("MouthTickCount").unwrap_or(0) as i32,
                        }
                    };
                    be.insert("DoingAnimation", Value::Byte(e as i8));
                    be.insert("MouthTickCount", Value::Int(n));
                    w.set_be(p, Some(be.clone()));
                    be.insert("x", Value::Int(p[0]));
                    be.insert("y", Value::Int(p[1]));
                    be.insert("z", Value::Int(p[2]));
                    w.fx(Fx::Be(p, be));
                }
            }
            _ => {
                self.mouth_since.remove(&p);
                self.cons_pow.remove(&p);
            }
        }
    }

    /// パワードレール・アクティベーターレール: まっすぐつながった同じレールへ 8 個まで
    fn rails(&mut self, t: &Table, w: &mut dyn World, p: P) {
        let r0 = w.get(p);
        let K::Rail { activator, .. } = t.kind(r0) else { return };
        let dir = state::get_i(w.blocks(), r0, "rail_direction").unwrap_or(0);
        let axis_x = matches!(dir, 1 | 2 | 3);
        let (a, b) = if axis_x { (4u8, 5u8) } else { (2u8, 3u8) };
        // 線を集める（上下 1 段の坂も）
        let mut line: Vec<P> = vec![p];
        for f in [a, b] {
            let mut cur = p;
            for _ in 0..16 {
                let n = side(cur, f);
                let cands = [n, side(n, 1), side(n, 0)];
                let mut next = None;
                for c in cands {
                    if let K::Rail { activator: ac, .. } = t.kind(w.get(c)) {
                        if ac == activator {
                            next = Some(c);
                            break;
                        }
                    }
                }
                match next {
                    Some(c) => {
                        if f == a {
                            line.insert(0, c);
                        } else {
                            line.push(c);
                        }
                        cur = c;
                    }
                    None => break,
                }
            }
        }
        let direct: Vec<bool> = line.iter().map(|&q| self.power_at(t, w, q, None) > 0).collect();
        let n = line.len();
        for i in 0..n {
            let on = (0..n).any(|j| direct[j] && (i as i32 - j as i32).unsigned_abs() <= 8);
            let q = line[i];
            let r = w.get(q);
            if let K::Rail { on: cur, .. } = t.kind(r) {
                if cur != on {
                    let r2 = state::set(w.blocks(), r, &[("rail_data_bit", V::B(on))]);
                    self.put(t, w, q, r2);
                }
            }
        }
    }

    // ---- 感圧板 ----

    /// その tick に乗っている物（位置 → (人とモブ, 物)）。感圧板の上だけ数える。
    pub fn plates_tick(&mut self, t: &Table, w: &mut dyn World, cells: &HashMap<P, (u32, u32)>) {
        let now = self.now;
        for (&p, &(mobs, items)) in cells {
            let r = w.get(p);
            let K::PressurePlate { power, kind } = t.kind(r) else { continue };
            let want = plate_power(kind, mobs, items);
            if want > power || (want > 0 && !self.plates.contains_key(&p)) {
                if want != power {
                    let r2 = plate_state(w, r, kind, want);
                    self.put(t, w, p, r2);
                    if kind != Plate::Detector {
                        w.fx(Fx::Sound("power.on", p, r2 as i32));
                    }
                }
                let back = if matches!(kind, Plate::Light | Plate::Heavy) { 10 } else { 20 };
                if !self.plates.contains_key(&p) {
                    self.task(now + back, Task::Plate(p));
                }
                self.plates.insert(p, now + back);
            }
        }
        self.plate_counts = cells.clone();
    }

    fn plate_check(&mut self, t: &Table, w: &mut dyn World, p: P) {
        let now = self.now;
        let r = w.get(p);
        let K::PressurePlate { power, kind } = t.kind(r) else {
            self.plates.remove(&p);
            return;
        };
        let (mobs, items) = self.plate_counts.get(&p).copied().unwrap_or((0, 0));
        let want = plate_power(kind, mobs, items);
        if want != power {
            let r2 = plate_state(w, r, kind, want);
            self.put(t, w, p, r2);
            if want == 0 && kind != Plate::Detector {
                w.fx(Fx::Sound("power.off", p, r2 as i32));
            }
        }
        if want > 0 {
            let back = if matches!(kind, Plate::Light | Plate::Heavy) { 10 } else { 20 };
            self.plates.insert(p, now + back);
            self.task(now + back, Task::Plate(p));
        } else {
            self.plates.remove(&p);
        }
    }

    // ---- 日照センサー ----

    /// 1 秒ごと。time は 1 日の時刻（0〜24000）
    pub fn daylight_tick(&mut self, t: &Table, w: &mut dyn World, time: i64, storm: (bool, bool)) {
        self.day_time = time;
        self.day_storm = storm;
        let list: Vec<P> = self.daylight.iter().copied().collect();
        for p in list {
            let r = w.get(p);
            let K::Daylight { power, inverted } = t.kind(r) else {
                self.daylight.remove(&p);
                continue;
            };
            if !w.active(p) {
                continue;
            }
            let v = daylight_level(time, inverted, w.sky(p), storm);
            if v != power {
                let r2 = state::set(w.blocks(), r, &[("redstone_signal", V::I(v as i32))]);
                self.put(t, w, p, r2);
            }
        }
    }

    // ---- 右クリック ----

    /// 部品を右クリック（リピーターの遅延・コンパレーターのモード・日照センサーの反転）。新しいブロックを返す。
    pub fn on_use(&mut self, t: &Table, w: &mut dyn World, p: P) -> Option<u32> {
        let r = w.get(p);
        let r2 = match t.kind(r) {
            K::Repeater { delay, .. } => state::set(w.blocks(), r, &[("repeater_delay", V::I((delay as i32) % 4))]),
            K::Comparator { sub, .. } => {
                // 引き算へは power.off・比べるへは power.on、data は変わった後の番号（BDS 1.26.70.3）
                let nr = state::set(w.blocks(), r, &[("output_subtract_bit", V::B(!sub))]);
                w.fx(Fx::Sound(if sub { "power.on" } else { "power.off" }, p, nr as i32));
                nr
            }
            K::Daylight { .. } => {
                // 切り替えた瞬間に、新しい向きの信号にする（BDS 1.26.70.3: 昼の 10 → 反転で 5）
                let inv = state::short(w.blocks(), r) == "daylight_detector";
                let n = if inv { "minecraft:daylight_detector_inverted" } else { "minecraft:daylight_detector" };
                let r2 = state::rename(w.blocks(), r, n)?;
                let v = daylight_level(self.day_time, inv, w.sky(p), self.day_storm);
                state::set(w.blocks(), r2, &[("redstone_signal", V::I(v as i32))])
            }
            _ => return None,
        };
        Some(r2)
    }

    // ---- 保存 ----

    /// 続きの予約を文字にする（リピーターの予約・ランプを消す予約・火のついた TNT）。ピストンの動きは先に終わらせる。
    pub fn save_text(&mut self, t: &Table, w: &mut dyn World) -> String {
        self.finish_moves(t, w);
        let now = self.now;
        let mut s = String::new();
        for (p, d) in &self.rep_due {
            s += &format!("rep {} {} {} {}\n", p[0], p[1], p[2], d.saturating_sub(now));
        }
        for (p, d) in &self.lamp_off {
            s += &format!("lamp {} {} {} {}\n", p[0], p[1], p[2], d.saturating_sub(now));
        }
        // 見直しの予約（信号の変化は 2 tick 遅れて見える）。保存しないと、動力を切った・入れた直後の入れ替え・停止で合図が消え、
        // ピストンが伸びたまま（縮んだまま）残る（12/23 運営。216 台を動かしながらの入れ替えで 26〜41 台）
        let mut seen: HashSet<(u64, P)> = HashSet::default();
        for (at, list) in &self.touch_at {
            for p in list.iter().filter(|p| seen.insert((*at, **p))) {
                s += &format!("touch {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now));
            }
        }
        // 前のブロックが見えている間の場所: 読み直したあとは今のブロックが見えるので、見え方が変わる tick に見直すだけ
        for (p, (_, q)) in &self.pview {
            for (at, _) in q {
                s += &format!("touch {} {} {} {}\n", p[0], p[1], p[2], (at + 2).saturating_sub(now));
            }
        }
        for p in &self.caps_next {
            s += &format!("cap {} {} {} 0\n", p[0], p[1], p[2]);
        }
        for (p, v) in &self.comp_out {
            s += &format!("comp {} {} {} {}\n", p[0], p[1], p[2], v);
        }
        for (at, list) in &self.tasks {
            for task in list {
                match task {
                    Task::Tnt(p) => s += &format!("tnt {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    // オブザーバーの光る予約・戻す予約。保存しないと、光った状態で保存されたオブザーバーが戻らず、
                    // 入れ替え・再起動のあと反応しなくなる（12/16 運営）
                    Task::ObsOn(p) => s += &format!("obson {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    Task::ObsOff(p) => s += &format!("obsoff {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    // 観察者の後ろのピストン・ランプ・ディスペンサーが出す・感圧板の見直し・的ブロックの切れ。保存しないと、
                    // 保存した時（入れ替え・再起動）にちょうど予約のあった装置が止まったまま残る（12/18 #1521）
                    Task::ObsPiston(p, o) => s += &format!("obspiston {} {} {} {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now), o[0], o[1], o[2]),
                    Task::LampOn(p) => s += &format!("lampon {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    Task::LampOffFront(p) => s += &format!("lampofffront {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    Task::Fire(p) => s += &format!("fire {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    Task::Plate(p) => s += &format!("plate {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    Task::Shape(p) => s += &format!("shape {} {} {} {}\n", p[0], p[1], p[2], at.saturating_sub(now)),
                    _ => {}
                }
            }
        }
        // 信号を受けている扉・トラップドア・柵の門など。保存しないと「前から受けていた」ことを忘れ、再起動のあと信号が切れても
        // 開いたままになった（BDS 1.26.70.3 は再起動のあとに切ると閉じ、手で開けた物は開いたまま。12/23 par Karo1223mU）
        for (p, _) in self.cons_pow.iter().filter(|x| *x.1) {
            s += &format!("pow {} {} {} 0\n", p[0], p[1], p[2]);
        }
        for p in &self.daylight {
            s += &format!("day {} {} {} 0\n", p[0], p[1], p[2]);
        }
        for (p, (pw, until)) in &self.target_on {
            s += &format!("target {} {} {} {} {}\n", p[0], p[1], p[2], until.saturating_sub(now), pw);
        }
        s
    }

    pub fn load_text(&mut self, s: &str, now: u64) {
        self.now = now;
        for line in s.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 5 {
                continue;
            }
            let n = |i: usize| f.get(i).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let p = [n(1) as i32, n(2) as i32, n(3) as i32];
            let v = n(4).max(0) as u64;
            match f[0] {
                "obspiston" if f.len() == 8 => self.task(now + v, Task::ObsPiston(p, [n(5) as i32, n(6) as i32, n(7) as i32])),
                "lampon" => self.task(now + v, Task::LampOn(p)),
                "lampofffront" => self.task(now + v, Task::LampOffFront(p)),
                "fire" => self.task(now + v, Task::Fire(p)),
                "plate" => self.task(now + v, Task::Plate(p)),
                "shape" => self.task(now + v, Task::Shape(p)),
                "target" if f.len() == 6 => {
                    self.target_on.insert(p, (n(5).clamp(0, 15) as u8, now + v));
                    self.task(now + v, Task::TargetOff(p));
                }
                "rep" => {
                    self.rep_due.insert(p, now + v);
                }
                "lamp" => {
                    self.lamp_off.insert(p, now + v);
                    self.task(now + v, Task::LampOff(p));
                }
                "comp" => {
                    self.comp_out.insert(p, v.min(15) as u8);
                }
                "touch" => self.touch(now + v, p),
                "cap" => {
                    self.caps_next.insert(p);
                }
                "tnt" => self.task(now + v, Task::Tnt(p)),
                "obson" => {
                    self.obs_pending.insert(p);
                    self.task(now + v, Task::ObsOn(p));
                }
                "obsoff" => self.task(now + v, Task::ObsOff(p)),
                "pow" => {
                    self.cons_pow.insert(p, true);
                }
                "day" => {
                    self.daylight.insert(p);
                }
                _ => {}
            }
        }
    }
}

trait DoorEq {
    fn eq_door(self) -> bool;
}
impl DoorEq for K {
    fn eq_door(self) -> bool {
        matches!(self, K::Door { .. })
    }
}

/// 面 → 水平の番号（北 0・東 1・南 2・西 3）
pub fn horiz_index(f: u8) -> usize {
    match f {
        2 => 0,
        5 => 1,
        3 => 2,
        _ => 3,
    }
}

/// つながり → 線が向く面。つながりが無ければ 4 方向（十字）、1 つなら反対側も。
pub fn shape_faces(l: &[bool; 4]) -> [bool; 4] {
    let n = l.iter().filter(|x| **x).count();
    match n {
        0 => [true; 4],
        1 => {
            let mut o = *l;
            let i = l.iter().position(|x| *x).unwrap();
            o[(i + 2) % 4] = true;
            o
        }
        _ => *l,
    }
}

/// 線が横からつながる部品か（f = 部品から線への面）
/// 線がその隣（f = 隣から見た線の側）へ向くか。BDS 1.26.70.3 で、線の東に置いて形（redstone_east など）を測った:
/// ピストンは押す面が線の側でなければ向く・レバーは線の側に付いていなければ向く・たいまつとボタンは床に立てたものだけ・
/// 引っかけフックは向かない・コンパレーターは 4 方向・中継はつながる軸だけ・オブザーバーは出口だけ
fn connectable(k: K, f: u8) -> bool {
    match k {
        K::Repeater { inp, .. } => f == inp || f == opp(inp),
        K::Observer { face, .. } => f == opp(face),
        K::Piston { face, .. } => face != f,
        K::Lever { att, .. } => att != f,
        K::Torch { att, .. } | K::Button { att, .. } => att == 0,
        K::Comparator { .. } | K::PressurePlate { .. } | K::RsBlock | K::Daylight { .. } | K::Target { .. } | K::Lectern { .. } | K::Sculk => true,
        _ => false,
    }
}

/// 再生中のジュークボックスか。Java の JukeboxBlock.ownSignal と同じく、再生中だけまわり（6 方向の隣）へ信号 15 を出す
/// （強い信号ではない: 隣のブロックを通しては伝わらない）。曲が終わると blocks/jukebox.rs の tick が印を下ろす。BDS では未確認
fn jukebox_on(t: &Table, r: u32, p: P) -> bool {
    t.flags(r) & JUKEBOX != 0 && crate::game::blocks::jukebox::playing(p)
}

/// レコードの強さ（コンパレーター）。レコードが入っている間ずっと（曲が終わっても）。Java 26.4 の jukebox_song の comparator_output
fn disc_signal(name: &str) -> u8 {
    match name.strip_prefix("minecraft:music_disc_").unwrap_or("") {
        "13" => 1,
        "cat" => 2,
        "blocks" => 3,
        "chirp" => 4,
        "far" => 5,
        "mall" => 6,
        "mellohi" | "flurry" => 7,
        "stal" | "bounce" => 8,
        "strad" => 9,
        "ward" | "tears" => 10,
        "11" | "creator_music_box" => 11,
        "wait" | "creator" => 12,
        "pigstep" | "precipice" => 13,
        "otherside" | "relic" => 14,
        "5" => 15,
        "lava_chicken" => 9,
        "" => 0,
        _ => 1,
    }
}

/// 棚なら（番号, 向き 0 南・1 西・2 北・3 東, 通電, powered_shelf_type）
pub fn shelf_info(w: &mut dyn World, q: P) -> Option<(u32, usize, bool, i32)> {
    let r = w.get(q);
    let b = w.blocks();
    if !state::short(b, r).ends_with("_shelf") {
        return None;
    }
    let f = match state::get_s(b, r, "minecraft:cardinal_direction") {
        Some("south") => 0,
        Some("west") => 1,
        Some("north") => 2,
        _ => 3,
    };
    Some((r, f, state::get_i(b, r, "powered_bit").unwrap_or(0) != 0, state::get_i(b, r, "powered_shelf_type").unwrap_or(0)))
}

/// 正面から見た（左, 右）の隣（南向きなら左は西）
pub fn shelf_sides(p: P, f: usize) -> (P, P) {
    let d = [[-1, 0], [0, -1], [1, 0], [0, 1]][f & 3];
    ([p[0] + d[0], p[1], p[2] + d[1]], [p[0] - d[0], p[1], p[2] - d[1]])
}

/// つながれる隣（同じ向きで通電している棚）の（番号, 型）
fn shelf_link(w: &mut dyn World, q: P, f: usize) -> Option<(u32, i32)> {
    shelf_info(w, q).filter(|x| x.1 == f && x.2).map(|x| (x.0, x.3))
}

fn container_slots(n: &str) -> usize {
    match n {
        "chest" | "trapped_chest" | "barrel" => 27,
        _ if n.ends_with("copper_chest") => 27,
        "hopper" => 5,
        "dispenser" | "dropper" | "crafter" => 9,
        "furnace" | "lit_furnace" | "blast_furnace" | "lit_blast_furnace" | "smoker" | "lit_smoker" => 3,
        "brewing_stand" => 5,
        "jukebox" | "lectern" | "decorated_pot" => 0,
        "chiseled_bookshelf" => 6,
        _ if n.ends_with("shulker_box") => 27,
        _ => 27,
    }
}

/// 感圧板の強さを状態へ（ディテクターレールは rail_data_bit）
fn plate_state(w: &mut dyn World, r: u32, kind: Plate, want: u8) -> u32 {
    if kind == Plate::Detector {
        state::set(w.blocks(), r, &[("rail_data_bit", V::B(want > 0))])
    } else {
        state::set(w.blocks(), r, &[("redstone_signal", V::I(want as i32))])
    }
}

fn plate_power(kind: Plate, mobs: u32, items: u32) -> u8 {
    match kind {
        // ディテクターレール: 数えるのはトロッコだけ（mod.rs で分けている）
        Plate::Detector => {
            if mobs > 0 {
                15
            } else {
                0
            }
        }
        Plate::Wood => {
            if mobs + items > 0 {
                15
            } else {
                0
            }
        }
        Plate::Stone => {
            if mobs > 0 {
                15
            } else {
                0
            }
        }
        Plate::Light => (mobs + items).min(15) as u8,
        Plate::Heavy => ((mobs + items).div_ceil(10)).min(15) as u8,
    }
}

/// 日照センサーの強さ（晴れ・空が見える前提）
pub fn daylight_power(time: i64, inverted: bool) -> u8 {
    daylight_level(time, inverted, 15, (false, false))
}

/// 日照センサーの強さ。sky = その場所の空の光。暗さは Java の updateSkyBrightness（雨・雷でそれぞれ 11/16 倍の明るさ）で、
/// 12/22 BDS 1.26.70.3 と合う: 昼の 6000 は 晴れ 15・雨 12・雷 10、反転は 0・3・5
pub fn daylight_level(time: i64, inverted: bool, sky: u8, storm: (bool, bool)) -> u8 {
    let tod = time.rem_euclid(24000) as f64;
    let d0 = (tod / 24000.0 - 0.25).rem_euclid(1.0);
    let d1 = 0.5 - (d0 * std::f64::consts::PI).cos() / 2.0;
    let angle = (d0 * 2.0 + d1) / 3.0;
    let bright = 0.5 + 2.0 * (angle * std::f64::consts::TAU).cos().clamp(-0.25, 0.25);
    let wet = if storm.0 { 1.0 - 5.0 / 16.0 } else { 1.0 };
    let loud = if storm.1 { 1.0 - 5.0 / 16.0 } else { 1.0 };
    let darken = ((1.0 - bright * wet * loud) * 11.0) as i32;
    let mut i = sky as i32 - darken;
    if inverted {
        return (15 - i).clamp(0, 15) as u8;
    }
    if i > 0 {
        let mut f = angle * std::f64::consts::TAU;
        let f2 = if f < std::f64::consts::PI { 0.0 } else { std::f64::consts::TAU };
        f += (f2 - f) * 0.2;
        i = (i as f64 * f.cos()).round() as i32;
    }
    i.clamp(0, 15) as u8
}

/// 音符ブロックの楽器（下のブロック）
/// 音符ブロックの上の頭（BDS 1.26.70.3 で測った楽器の番号）。頭でなければ None・プレイヤーの頭は Some(None)（鳴らない）
pub fn head_above(n: &str) -> Option<Option<i32>> {
    Some(match n {
        "zombie_head" => Some(20),
        "skeleton_skull" => Some(21),
        "creeper_head" => Some(22),
        "dragon_head" => Some(23),
        "wither_skeleton_skull" => Some(24),
        "piglin_head" => Some(25),
        "player_head" => None,
        _ => return None,
    })
}

pub fn instrument(n: &str) -> i32 {
    match n {
        _ if n.ends_with("_planks") || n.ends_with("_log") || n.ends_with("_wood") || n.contains("stem") || n.ends_with("hyphae") || n == "noteblock" || n == "bookshelf" || n.ends_with("chest") || n == "crafting_table" => 4,
        "sand" | "red_sand" | "gravel" | "concrete_powder" | "suspicious_sand" | "suspicious_gravel" => 2,
        _ if n.ends_with("concrete_powder") => 2,
        _ if n.contains("glass") || n == "sea_lantern" || n == "beacon" => 3,
        _ if n.ends_with("wool") => 7,
        "clay" | "infested_stone" => 5,
        "gold_block" => 6,
        "packed_ice" => 8,
        "bone_block" => 9,
        "iron_block" => 10,
        "soul_sand" => 11,
        "pumpkin" | "carved_pumpkin" | "lit_pumpkin" => 12,
        "emerald_block" => 13,
        "hay_block" => 14,
        "glowstone" => 15,
        _ if n.contains("stone") || n.contains("brick") || n.contains("deepslate") || n.ends_with("ore") || n == "obsidian" || n == "netherrack" || n.ends_with("terracotta") || n.contains("concrete") || n == "bedrock" => 1,
        _ => 0,
    }
}

#[allow(dead_code)]
fn unused_flags() -> u16 {
    BREAKS | HAS_BE | HONEY | IMMOVABLE | LIQUID | SLIME
}

/// レールのつながりを決めるときの読み口（blocks/rail.rs）
struct RsRail<'a>(&'a mut dyn World);

impl crate::game::blocks::rail::Access for RsRail<'_> {
    fn get(&mut self, p: P) -> u32 {
        self.0.get(p)
    }
    fn blocks(&self) -> &crate::data::Blocks {
        self.0.blocks()
    }
}
