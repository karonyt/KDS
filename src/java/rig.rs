//! 独自エンティティを骨ごとに動かす（Java 版）。統合版のクライアントのアニメーション（リソースパックの animations）を
//! サーバーで計算し、骨ごとの item_display の transformation で見せる。
//!
//! - 表: リソースパックの担当（tools/java-rp/convert.py の entity_rig）が書く `entity-rigs.json`（パックの横）。
//!   骨（親・pivot・休みの回転・item model）と、client_entity の scripts.animate のアニメーション（Molang かキーフレーム）。
//! - 座標: 統合版の geometry の x を返したもの（F。Blockbench と同じ）。回転は統合版の度のまま、F では
//!   Rz(z)·Ry(−y)·Rx(−x)（convert.py の _bed_rot と同じ向き。ブロックの向きで確かめたもの）。
//! - 骨の形は item model（骨の箱だけ・休みの位置のまま）。item_display は 180° 回してから描く（正面の北が南を向く）ので、
//!   見せる回転は Ry(180) で挟む（x・z の回りの向きが返る）。
//! - アニメーションの重さ（animate の条件の値）で足し合わせる。回転・位置は足す、大きさは掛ける。
//! - 答える query: anim_time・life_time・property・体力・地面・子ども・variant・頭の向き・動いた距離など（ほかは 0）。
//!   pre_animation・initialize の variable も評価する。
//! - アニメーションコントローラー（convert.py の "ctrl"）: 状態ごとのアニメーション・遷移（上から最初に成り立ったもの・1 回に 1 つ）・
//!   on_entry / on_exit。状態に入った時にアニメーションの時刻を 0 に戻す。all/any_animation(s)_finished は今の状態のアニメーションが
//!   1 回流れ切ったか。blend_transition は無視（Java の補間 4 tick でならす）。is_in_water は 0（地形を見ない）
//! - 送るのは 4 tick ごと・変わった骨だけ（補間 4 tick・丸めて小さな揺れは送らない）。見ている人から遠い（24 マス）ものは動かさない。

use crate::game::bp::molang::{self, Env, Expr, Q, Scope, Sym, V};
use crate::game::mobs::Mob;
use serde_json::Value as J;
use std::collections::HashMap;
use std::sync::OnceLock;

pub(crate) struct Bone {
    parent: i32,
    pv: [f32; 3],
    rest: [f32; 3],
    /// item model（箱の無い骨は None）
    pub(crate) model: Option<String>,
}

enum Chan {
    None,
    Exprs([Expr; 3]),
    /// (時刻, 前の値, 後の値, なめらか)
    Keys(Vec<(f32, [Expr; 3], [Expr; 3], bool)>),
}

struct BoneAnim {
    bone: usize,
    rot: Chan,
    pos: Chan,
    scale: Chan,
}

enum Loop {
    Once,
    Loop,
    Hold,
}

struct Anim {
    looping: Loop,
    len: f32,
    bones: Vec<BoneAnim>,
}

struct CState {
    /// (anims の番号, 重さ)
    anims: Vec<(usize, Option<Expr>)>,
    /// (行き先の状態, 条件)
    trans: Vec<(usize, Expr)>,
    entry: Vec<Expr>,
    exit: Vec<Expr>,
}

struct Ctrl {
    initial: usize,
    states: Vec<CState>,
    weight: Option<Expr>,
}

pub(crate) struct Rig {
    pub(crate) bones: Vec<Bone>,
    anims: Vec<Anim>,
    ctrls: Vec<Ctrl>,
    /// (anims の番号, 条件。無ければいつも 1)
    animate: Vec<(usize, Option<Expr>)>,
    pre: Vec<Expr>,
    init: Vec<Expr>,
}

fn e3(v: &J) -> Option<[Expr; 3]> {
    match v {
        J::Array(a) if a.len() == 3 => Some([molang::from_json(&a[0])?, molang::from_json(&a[1])?, molang::from_json(&a[2])?]),
        J::Number(_) | J::String(_) => {
            let e = molang::from_json(v)?;
            Some([e.clone(), e.clone(), e])
        }
        _ => None,
    }
}

fn chan(v: Option<&J>) -> Chan {
    let Some(v) = v else { return Chan::None };
    if let Some(e) = e3(v) {
        return Chan::Exprs(e);
    }
    let J::Object(o) = v else { return Chan::None };
    let mut keys = vec![];
    for (t, kv) in o {
        let Ok(t) = t.trim().parse::<f32>() else { continue };
        let (pre, post, smooth) = match kv {
            J::Object(k) => {
                let post = k.get("post").or(k.get("pre")).and_then(e3);
                let pre = k.get("pre").and_then(e3).or_else(|| post.clone());
                let smooth = k.get("lerp_mode").and_then(|x| x.as_str()) == Some("catmullrom");
                match (pre, post) {
                    (Some(a), Some(b)) => (a, b, smooth),
                    _ => continue,
                }
            }
            _ => match e3(kv) {
                Some(a) => (a.clone(), a, false),
                None => continue,
            },
        };
        keys.push((t, pre, post, smooth));
    }
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    if keys.is_empty() { Chan::None } else { Chan::Keys(keys) }
}

fn f3(v: &J, d: f32) -> [f32; 3] {
    let g = |i: usize| v.get(i).and_then(|x| x.as_f64()).map(|x| x as f32).unwrap_or(d);
    [g(0), g(1), g(2)]
}

fn parse_rig(v: &J) -> Option<Rig> {
    let bones: Vec<Bone> = v["bones"]
        .as_array()?
        .iter()
        .map(|b| Bone { parent: b["p"].as_i64().unwrap_or(-1) as i32, pv: f3(&b["pv"], 0.0), rest: f3(&b["r"], 0.0), model: b["m"].as_str().map(String::from) })
        .collect();
    let names: HashMap<String, usize> = v["bones"].as_array()?.iter().enumerate().filter_map(|(i, b)| Some((b["n"].as_str()?.to_string(), i))).collect();
    let mut anims = vec![];
    let mut by_name = HashMap::new();
    for (name, a) in v["anims"].as_object()? {
        let looping = match &a["loop"] {
            J::Bool(true) => Loop::Loop,
            J::String(s) if s == "hold_on_last_frame" => Loop::Hold,
            _ => Loop::Once,
        };
        let mut bs = vec![];
        let mut last_key = 0.0f32;
        for (bn, bv) in a["bones"].as_object().into_iter().flatten() {
            let Some(&bone) = names.get(&bn.to_lowercase()) else { continue };
            let ba = BoneAnim { bone, rot: chan(bv.get("rotation")), pos: chan(bv.get("position")), scale: chan(bv.get("scale")) };
            for c in [&ba.rot, &ba.pos, &ba.scale] {
                if let Chan::Keys(k) = c {
                    last_key = last_key.max(k.last().map(|x| x.0).unwrap_or(0.0));
                }
            }
            bs.push(ba);
        }
        let len = a["len"].as_f64().map(|x| x as f32).unwrap_or(last_key);
        by_name.insert(name.clone(), anims.len());
        anims.push(Anim { looping, len, bones: bs });
    }
    let animate: Vec<(usize, Option<Expr>)> = v["animate"]
        .as_array()?
        .iter()
        .filter_map(|e| {
            let i = *by_name.get(e.get(0)?.as_str()?)?;
            let c = e.get(1).filter(|c| !c.is_null()).and_then(molang::from_json);
            Some((i, c))
        })
        .collect();
    let exprs_of = |x: &J| -> Vec<Expr> { x.as_array().map(|a| a.iter().filter_map(molang::from_json).collect()).unwrap_or_default() };
    let exprs = |k: &str| exprs_of(&v[k]);
    let anim_list = |x: &J| -> Vec<(usize, Option<Expr>)> {
        x.as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let i = *by_name.get(e.get(0)?.as_str()?)?;
                Some((i, e.get(1).filter(|c| !c.is_null()).and_then(molang::from_json)))
            })
            .collect()
    };
    let ctrls: Vec<Ctrl> = v["ctrl"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let states: Vec<CState> = c["st"]
                .as_array()?
                .iter()
                .map(|st| CState {
                    anims: anim_list(&st["a"]),
                    trans: st["t"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|t| Some((t.get(0)?.as_u64()? as usize, molang::from_json(t.get(1)?)?)))
                        .collect(),
                    entry: exprs_of(&st["en"]),
                    exit: exprs_of(&st["ex"]),
                })
                .collect();
            if states.is_empty() {
                return None;
            }
            let initial = (c["i"].as_u64().unwrap_or(0) as usize).min(states.len() - 1);
            Some(Ctrl { initial, states, weight: c.get("w").filter(|w| !w.is_null()).and_then(molang::from_json) })
        })
        .collect();
    if animate.is_empty() && ctrls.is_empty() {
        return None;
    }
    Some(Rig { bones, anims, ctrls, animate, pre: exprs("pre"), init: exprs("init") })
}

/// 統合版の名前 → 骨と動き（パックの横の entity-rigs.json。無ければ空）
pub(crate) fn rig(id: &str) -> Option<&'static Rig> {
    static T: OnceLock<HashMap<String, Rig>> = OnceLock::new();
    T.get_or_init(|| {
        let t = super::rpack::side_table("entity-rigs.json");
        let Ok(J::Object(o)) = serde_json::from_str::<J>(&t) else { return HashMap::new() };
        let m: HashMap<String, Rig> = o.iter().filter_map(|(k, v)| Some((k.clone(), parse_rig(v)?))).collect();
        if !m.is_empty() {
            eprintln!("java: 骨ごとに動かす独自エンティティ {} 種", m.len());
        }
        m
    })
    .get(id)
}

/// 1 体ぶんの控え（ents.rs の Tracked）
#[derive(Default)]
pub(crate) struct State {
    /// animate ごとの始まった時刻（秒。動いていなければ None）
    started: Vec<Option<f32>>,
    /// コントローラーごとの (今の状態, 入った時刻（秒）)。入る前は None
    cstate: Vec<Option<(usize, f32)>>,
    vars: HashMap<u32, V>,
    inited: bool,
    /// 骨（形のあるもの）ごとの送った値（丸めたもの）
    sent: Vec<[i32; 10]>,
    /// 歩いた距離の合計（query.modified_distance_moved）
    dist: f32,
    speed: f32,
    tick: u32,
}

struct E<'a> {
    m: &'a Mob,
    st: &'a mut State,
    temp: HashMap<u32, V>,
    anim_time: f32,
    life: f32,
    rnd: u64,
    /// コントローラーの今の状態のアニメーションが（全部・どれか）流れ切ったか
    fin_all: bool,
    fin_any: bool,
}

impl Env for E<'_> {
    fn query(&mut self, q: Q, a: &[V]) -> V {
        let m = self.m;
        let n = V::N;
        let b = V::from;
        match q {
            Q::AnimTime => n(self.anim_time),
            Q::LifeTime => n(self.life),
            Q::Property | Q::HasProperty => {
                let Some(V::S(name)) = a.first().copied() else { return n(0.0) };
                let Some(e) = m.def().custom.and_then(crate::game::mobs::custom::entity) else { return n(0.0) };
                let Some(i) = e.prop_index(molang::sym_str(name)) else { return n(0.0) };
                if q == Q::HasProperty {
                    return b(true);
                }
                use crate::game::addon_entities::{PKind, PVal};
                match (m.props.get(i as usize), &e.props[i as usize].kind) {
                    (Some(PVal::I(x)), PKind::Enum(vals, _)) => vals.get(*x as usize).map(|v| V::S(molang::sym(v))).unwrap_or(n(0.0)),
                    (Some(PVal::I(x)), _) => n(*x as f32),
                    (Some(PVal::F(x)), _) => n(*x),
                    _ => n(0.0),
                }
            }
            Q::IsBaby => b(m.is_baby()),
            Q::IsAdult => b(!m.is_baby()),
            Q::Variant => n(m.variant as f32),
            Q::MarkVariant => n(m.def().mark_variant.max(m.mark) as f32),
            Q::SkinId => n(m.def().skin_id as f32),
            Q::Health => n(m.health),
            Q::MaxHealth => n(m.def().health),
            Q::IsOnGround => b(m.on_ground),
            Q::IsAlive => b(m.dead.is_none()),
            Q::IsMoving => b(self.st.speed > 0.01),
            Q::GroundSpeed => n(self.st.speed * 20.0),
            Q::VerticalSpeed => n(m.vel[1] * 20.0),
            Q::ModifiedDistanceMoved => n(self.st.dist),
            Q::BodyYRotation => n(m.yaw),
            Q::HeadYRotation => n(m.head_yaw),
            Q::TargetXRotation => n(m.pitch),
            Q::TargetYRotation => n(molang_wrap(m.head_yaw - m.yaw)),
            Q::Scale => n(m.scale()),
            Q::AllAnimationsFinished => b(self.fin_all),
            Q::AnyAnimationFinished => b(self.fin_any),
            _ => n(0.0),
        }
    }
    fn var(&mut self, scope: Scope, name: Sym) -> Option<V> {
        match scope {
            Scope::Var => self.st.vars.get(&name.0).copied(),
            _ => self.temp.get(&name.0).copied(),
        }
    }
    fn set_var(&mut self, scope: Scope, name: Sym, v: V) {
        match scope {
            Scope::Var => {
                self.st.vars.insert(name.0, v);
            }
            _ => {
                self.temp.insert(name.0, v);
            }
        }
    }
    fn random(&mut self) -> f32 {
        let mut x = self.rnd | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rnd = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn molang_wrap(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a > 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

fn ev3(e: &[Expr; 3], env: &mut E) -> [f32; 3] {
    [e[0].num(env), e[1].num(env), e[2].num(env)]
}

fn sample(c: &Chan, t: f32, env: &mut E) -> Option<[f32; 3]> {
    match c {
        Chan::None => None,
        Chan::Exprs(e) => Some(ev3(e, env)),
        Chan::Keys(k) => {
            let i = k.iter().position(|x| x.0 > t);
            Some(match i {
                None => ev3(&k[k.len() - 1].2, env),
                Some(0) => ev3(&k[0].1, env),
                Some(i) => {
                    let (t0, _, a, sm0) = &k[i - 1];
                    let (t1, b, _, sm1) = &k[i];
                    let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
                    let va = ev3(a, env);
                    let vb = ev3(b, env);
                    if *sm0 || *sm1 {
                        // catmullrom: 前後の点も使う
                        let vp = if i >= 2 { ev3(&k[i - 2].2, env) } else { va };
                        let vn = if i + 1 < k.len() { ev3(&k[i + 1].1, env) } else { vb };
                        let cr = |p0: f32, p1: f32, p2: f32, p3: f32| {
                            let t2 = f * f;
                            let t3 = t2 * f;
                            0.5 * (2.0 * p1 + (-p0 + p2) * f + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
                        };
                        [cr(vp[0], va[0], vb[0], vn[0]), cr(vp[1], va[1], vb[1], vn[1]), cr(vp[2], va[2], vb[2], vn[2])]
                    } else {
                        [va[0] + (vb[0] - va[0]) * f, va[1] + (vb[1] - va[1]) * f, va[2] + (vb[2] - va[2]) * f]
                    }
                }
            })
        }
    }
}

// ---- 回転（四元数 [x, y, z, w]） ----
type Qt = [f32; 4];

fn qaxis(axis: usize, deg: f32) -> Qt {
    let h = deg.to_radians() / 2.0;
    let mut q = [0.0, 0.0, 0.0, h.cos()];
    q[axis] = h.sin();
    q
}
fn qmul(a: Qt, b: Qt) -> Qt {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn qrot(q: Qt, v: [f32; 3]) -> [f32; 3] {
    let p = qmul(qmul(q, [v[0], v[1], v[2], 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    [p[0], p[1], p[2]]
}
/// 統合版の度 → F の回転（convert.py の _bed_rot: Rz(z)·Ry(−y)·Rx(−x)）
fn bed_rot(r: [f32; 3]) -> Qt {
    qmul(qaxis(2, r[2]), qmul(qaxis(1, -r[1]), qaxis(0, -r[0])))
}

/// 骨（形のあるもの）ごとの見せ方: (translation, left_rotation, scale)。単位はブロック（attr = 大きさ）
pub(crate) struct Pose {
    pub(crate) t: [f32; 3],
    pub(crate) q: Qt,
    pub(crate) s: [f32; 3],
}

/// 動きを 1 回計算する。moved = 1 tick あたりの横の移動（EVERY tick の平均）。size = item_display の scale（convert の倍率込み）・attr = モブの大きさ。
/// 形のある骨ごとの見せ方を返す（骨の並びの順。形の無い骨は飛ばす）
pub(crate) fn pose(rig: &Rig, st: &mut State, m: &Mob, moved: f32, size: f32, attr: f32) -> Vec<Pose> {
    st.dist += moved * EVERY as f32;
    st.speed = moved;
    let life = m.age as f32 / 20.0;
    let mut env = E { m, st, temp: HashMap::new(), anim_time: 0.0, life, rnd: m.age.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678, fin_all: false, fin_any: false };
    if !env.st.inited {
        env.st.inited = true;
        for e in &rig.init {
            e.eval(&mut env);
        }
    }
    for e in &rig.pre {
        env.temp.clear();
        e.eval(&mut env);
    }
    let nb = rig.bones.len();
    let mut rot = vec![[0.0f32; 3]; nb];
    let mut pos = vec![[0.0f32; 3]; nb];
    let mut scl = vec![[1.0f32; 3]; nb];
    if env.st.started.len() != rig.animate.len() {
        env.st.started = vec![None; rig.animate.len()];
    }
    for (ai, (anim_i, cond)) in rig.animate.iter().enumerate() {
        env.anim_time = 0.0;
        let w = match cond {
            Some(c) => {
                env.temp.clear();
                c.num(&mut env)
            }
            None => 1.0,
        };
        if w <= 0.0 {
            env.st.started[ai] = None;
            continue;
        }
        let start = *env.st.started[ai].get_or_insert(life);
        play(&rig.anims[*anim_i], (life - start).max(0.0), w, &mut env, &mut rot, &mut pos, &mut scl);
    }
    // コントローラー
    if env.st.cstate.len() != rig.ctrls.len() {
        env.st.cstate = vec![None; rig.ctrls.len()];
    }
    for (ci, c) in rig.ctrls.iter().enumerate() {
        let (mut si, mut since) = match env.st.cstate[ci] {
            Some(x) => x,
            None => {
                env.anim_time = 0.0;
                for e in &c.states[c.initial].entry {
                    env.temp.clear();
                    e.eval(&mut env);
                }
                (c.initial, life)
            }
        };
        // 遷移（上から最初に成り立ったもの）。all_animations_finished は今の状態のアニメーションが 1 回流れ切ったか
        {
            let t = (life - since).max(0.0);
            let lens: Vec<f32> = c.states[si].anims.iter().map(|(i, _)| rig.anims[*i].len).collect();
            env.fin_all = lens.iter().all(|&l| t >= l);
            env.fin_any = lens.iter().any(|&l| t >= l);
            env.anim_time = t;
            let mut to = None;
            for (dst, cond) in &c.states[si].trans {
                env.temp.clear();
                if cond.num(&mut env) != 0.0 {
                    to = Some(*dst);
                    break;
                }
            }
            if let Some(dst) = to.filter(|&d| d < c.states.len()) {
                for e in &c.states[si].exit {
                    env.temp.clear();
                    e.eval(&mut env);
                }
                si = dst;
                since = life;
                env.anim_time = 0.0;
                for e in &c.states[si].entry {
                    env.temp.clear();
                    e.eval(&mut env);
                }
            }
        }
        env.st.cstate[ci] = Some((si, since));
        let cw = match &c.weight {
            Some(x) => {
                env.temp.clear();
                x.num(&mut env)
            }
            None => 1.0,
        };
        if cw <= 0.0 {
            continue;
        }
        let t = (life - since).max(0.0);
        for (anim_i, cond) in &c.states[si].anims {
            env.anim_time = t;
            let w = match cond {
                Some(x) => {
                    env.temp.clear();
                    x.num(&mut env)
                }
                None => 1.0,
            } * cw;
            if w > 0.0 {
                play(&rig.anims[*anim_i], t, w, &mut env, &mut rot, &mut pos, &mut scl);
            }
        }
    }
    // 骨の世界（F）での回転・大きさ・移動。親を先に
    let mut wq: Vec<Option<(Qt, [f32; 3], [f32; 3])>> = vec![None; nb];
    fn world(i: usize, rig: &Rig, rot: &[[f32; 3]], pos: &[[f32; 3]], scl: &[[f32; 3]], wq: &mut Vec<Option<(Qt, [f32; 3], [f32; 3])>>, depth: u32) -> (Qt, [f32; 3], [f32; 3]) {
        if let Some(x) = wq[i] {
            return x;
        }
        let b = &rig.bones[i];
        let r = [b.rest[0] + rot[i][0], b.rest[1] + rot[i][1], b.rest[2] + rot[i][2]];
        let q = bed_rot(r);
        let s = scl[i];
        // 統合版の位置は x を返す（F）
        let p = [-pos[i][0], pos[i][1], pos[i][2]];
        let rs_piv = qrot(q, [b.pv[0] * s[0], b.pv[1] * s[1], b.pv[2] * s[2]]);
        let tl = [p[0] + b.pv[0] - rs_piv[0], p[1] + b.pv[1] - rs_piv[1], p[2] + b.pv[2] - rs_piv[2]];
        let out = if b.parent >= 0 && (b.parent as usize) < rig.bones.len() && b.parent as usize != i && depth < 64 {
            let (pq, ps, pt) = world(b.parent as usize, rig, rot, pos, scl, wq, depth + 1);
            let tt = qrot(pq, [tl[0] * ps[0], tl[1] * ps[1], tl[2] * ps[2]]);
            (qmul(pq, q), [ps[0] * s[0], ps[1] * s[1], ps[2] * s[2]], [tt[0] + pt[0], tt[1] + pt[1], tt[2] + pt[2]])
        } else {
            (q, s, tl)
        };
        wq[i] = Some(out);
        out
    }
    let mut out = vec![];
    for i in 0..nb {
        if rig.bones[i].model.is_none() {
            continue;
        }
        let (q, s, t) = world(i, rig, &rot, &pos, &scl, &mut wq, 0);
        // item_display は 180° 回してから描く: Ry(180) で挟む（x・z が返る）
        let k = attr / 16.0;
        out.push(Pose { t: [-t[0] * k, t[1] * k, -t[2] * k], q: [-q[0], q[1], -q[2], q[3]], s: [size * s[0], size * s[1], size * s[2]] });
    }
    out
}

/// アニメーション 1 つを、時刻 t（秒・始まってから）・重さ w で骨の値へ足す
fn play(a: &Anim, mut t: f32, w: f32, env: &mut E, rot: &mut [[f32; 3]], pos: &mut [[f32; 3]], scl: &mut [[f32; 3]]) {
    if a.len > 0.0 {
        match a.looping {
            Loop::Loop => t %= a.len,
            Loop::Hold => t = t.min(a.len),
            Loop::Once if t > a.len => return,
            Loop::Once => {}
        }
    }
    env.anim_time = t;
    for ba in &a.bones {
        env.temp.clear();
        if let Some(v) = sample(&ba.rot, t, env) {
            for i in 0..3 {
                rot[ba.bone][i] += v[i] * w;
            }
        }
        if let Some(v) = sample(&ba.pos, t, env) {
            for i in 0..3 {
                pos[ba.bone][i] += v[i] * w;
            }
        }
        if let Some(v) = sample(&ba.scale, t, env) {
            for i in 0..3 {
                scl[ba.bone][i] *= 1.0 + (v[i] - 1.0) * w;
            }
        }
    }
}

/// 送るかどうかの丸め（変わった骨だけ送る）
pub(crate) fn changed(st: &mut State, i: usize, p: &Pose) -> bool {
    let key = [
        (p.t[0] * 128.0).round() as i32,
        (p.t[1] * 128.0).round() as i32,
        (p.t[2] * 128.0).round() as i32,
        (p.q[0] * 250.0).round() as i32,
        (p.q[1] * 250.0).round() as i32,
        (p.q[2] * 250.0).round() as i32,
        (p.q[3] * 250.0).round() as i32,
        (p.s[0] * 50.0).round() as i32,
        (p.s[1] * 50.0).round() as i32,
        (p.s[2] * 50.0).round() as i32,
    ];
    if st.sent.len() <= i {
        st.sent.resize(i + 1, [i32::MIN; 10]);
    }
    if st.sent[i] == key {
        return false;
    }
    st.sent[i] = key;
    true
}

/// 何 tick ごとに動かすか（その間は item_display の補間でつなぐ）
pub(crate) const EVERY: u32 = 4;

/// EVERY tick に 1 回だけ動かす（歩いた距離はその間の分をまとめて渡す）
pub(crate) fn due(st: &mut State) -> bool {
    st.tick = st.tick.wrapping_add(1);
    st.tick % EVERY == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bed_rot_matches_convert() {
        // convert.py の _bed_rot(r) = _euler(-x, -y, z) = Rz(z)·Ry(-y)·Rx(-x)。x 90 → F の y 軸が −z へ
        let q = bed_rot([90.0, 0.0, 0.0]);
        let v = qrot(q, [0.0, 1.0, 0.0]);
        assert!((v[2] + 1.0).abs() < 1e-5 && v[1].abs() < 1e-5, "{v:?}");
    }

    #[test]
    fn ctrl_parse() {
        let v = serde_json::json!({
            "bones": [{"n": "body", "p": -1, "pv": [0, 0, 0], "r": [0, 0, 0], "m": "karo:x"}],
            "anims": {"spawn": {"loop": false, "len": 1.0, "bones": {"body": {"rotation": [10, 0, 0]}}}, "idle": {"loop": true, "len": 2.0, "bones": {}}},
            "animate": [],
            "ctrl": [{"i": 0, "st": [
                {"a": [["spawn", null]], "t": [[1, "q.all_animations_finished"]], "en": ["v.x = 1;"], "ex": []},
                {"a": [["idle", null], ["nope", null]], "t": [], "en": [], "ex": []}
            ]}]
        });
        let r = parse_rig(&v).expect("rig");
        assert_eq!(r.ctrls.len(), 1);
        assert_eq!(r.ctrls[0].states.len(), 2);
        assert_eq!(r.ctrls[0].states[0].trans.len(), 1);
        assert_eq!(r.ctrls[0].states[0].entry.len(), 1);
        // 知らない名前のアニメーションは落とす
        assert_eq!(r.ctrls[0].states[1].anims.len(), 1);
    }

    #[test]
    fn keys_parse() {
        let c = chan(Some(&serde_json::json!({"1.0": [10, 20, 30], "0.0": {"post": [0, 0, 0], "lerp_mode": "catmullrom"}})));
        let Chan::Keys(k) = c else { panic!() };
        assert_eq!(k.len(), 2);
        assert_eq!(k[0].0, 0.0);
        assert!(k[0].3);
    }
}
