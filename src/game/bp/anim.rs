//! 行動パックのアニメーション（animations/*.json）とアニメーションコントローラー（animation_controllers/*.json）。
//! サーバーで動くのは、状態の移り変わり（transitions の Molang）と、on_entry・on_exit・timeline の中身だけ:
//! - "/コマンド" → コマンドを実行（実行者はそのモブ）
//! - "@s 出来事" → そのモブの出来事を起こす
//! - それ以外 → Molang（v.x = 1; など）
//!
//! 読むのは起動時に一度だけ（load）。モブの種類ごとに description.animations と scripts.animate を引いて、
//! 動かすもの（Run）の並びにしておく。毎 tick は状態の Molang を評価するだけ。

use super::molang::{self, Expr};
use serde_json::Value as J;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Cmd(String),
    Event(String),
    Molang(Expr),
}

fn acts(v: &J) -> Vec<Act> {
    let list: Vec<&str> = match v {
        J::Array(a) => a.iter().filter_map(|x| x.as_str()).collect(),
        J::String(s) => vec![s.as_str()],
        _ => vec![],
    };
    let mut out = vec![];
    for s in list {
        let t = s.trim();
        if let Some(c) = t.strip_prefix('/') {
            out.push(Act::Cmd(c.to_string()));
        } else if let Some(e) = t.strip_prefix("@s ") {
            out.push(Act::Event(e.trim().to_string()));
        } else if !t.is_empty() {
            match molang::parse(t) {
                Ok(e) => out.push(Act::Molang(e)),
                Err(err) => eprintln!("アドオン: アニメーションの式が読めない「{t}」: {err}"),
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct State {
    pub name: String,
    pub on_entry: Vec<Act>,
    pub on_exit: Vec<Act>,
    /// (行き先の番号, 条件)
    pub transitions: Vec<(u16, Expr)>,
    /// この状態で動かすアニメーション（短い名前, 条件）
    pub animations: Vec<(String, Option<Expr>)>,
}

#[derive(Debug, PartialEq)]
pub struct Controller {
    pub initial: u16,
    pub states: Vec<State>,
}

#[derive(Debug, PartialEq)]
pub struct Animation {
    pub length: f32,
    pub looping: bool,
    /// (秒, すること)。秒の順
    pub timeline: Vec<(f32, Vec<Act>)>,
}

#[derive(Default)]
pub struct Lib {
    pub controllers: HashMap<String, Arc<Controller>>,
    pub animations: HashMap<String, Arc<Animation>>,
}

static LIB: OnceLock<Lib> = OnceLock::new();

pub fn lib() -> &'static Lib {
    LIB.get_or_init(Lib::default)
}

fn parse_controller(v: &J) -> Option<Controller> {
    let st = v["states"].as_object()?;
    let names: Vec<&String> = st.keys().collect();
    let idx = |n: &str| names.iter().position(|x| x.as_str() == n).map(|i| i as u16);
    let initial = idx(v["initial_state"].as_str().unwrap_or("default")).unwrap_or(0);
    let states = st
        .iter()
        .map(|(name, s)| State {
            name: name.clone(),
            on_entry: acts(&s["on_entry"]),
            on_exit: acts(&s["on_exit"]),
            transitions: s["transitions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    let (to, cond) = t.as_object()?.iter().next()?;
                    Some((idx(to)?, molang::from_json(cond)?))
                })
                .collect(),
            animations: s["animations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| match a {
                    J::String(n) => Some((n.clone(), None)),
                    J::Object(o) => o.iter().next().map(|(n, c)| (n.clone(), molang::from_json(c))),
                    _ => None,
                })
                .collect(),
        })
        .collect();
    Some(Controller { initial, states })
}

fn parse_animation(v: &J) -> Animation {
    let mut timeline: Vec<(f32, Vec<Act>)> = v["timeline"].as_object().into_iter().flatten().filter_map(|(t, a)| Some((t.parse::<f32>().ok()?, acts(a)))).collect();
    timeline.sort_by(|a, b| a.0.total_cmp(&b.0));
    Animation {
        length: v["animation_length"].as_f64().map(|x| x as f32).unwrap_or_else(|| timeline.last().map(|x| x.0).unwrap_or(0.0)),
        looping: v["loop"].as_bool().unwrap_or(false),
        timeline,
    }
}

/// パックの animations/・animation_controllers/ を読む（上のパックが勝つ）
pub fn load(packs: &[crate::game::addon::Pack]) {
    let mut lib = Lib::default();
    for p in packs {
        for (_, j) in crate::game::addon::walk_json(&p.dir, "animation_controllers") {
            for (id, c) in j["animation_controllers"].as_object().into_iter().flatten() {
                if lib.controllers.contains_key(id) {
                    continue;
                }
                if let Some(c) = parse_controller(c) {
                    lib.controllers.insert(id.clone(), Arc::new(c));
                }
            }
        }
        for (_, j) in crate::game::addon::walk_json(&p.dir, "animations") {
            for (id, a) in j["animations"].as_object().into_iter().flatten() {
                lib.animations.entry(id.clone()).or_insert_with(|| Arc::new(parse_animation(a)));
            }
        }
    }
    if !lib.controllers.is_empty() || !lib.animations.is_empty() {
        eprintln!("アドオン: 行動パックのアニメーションコントローラー {} 個・アニメーション {} 個", lib.controllers.len(), lib.animations.len());
    }
    let _ = LIB.set(lib);
}

/// description の animations と scripts
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    /// 短い名前 → 本当の名前
    pub names: Vec<(String, String)>,
    /// scripts.animate（短い名前, 条件）
    pub animate: Vec<(String, Option<Expr>)>,
    /// scripts.initialize・pre_animation
    pub init: Vec<Expr>,
    pub pre: Vec<Expr>,
}

fn exprs(v: &J) -> Vec<Expr> {
    v.as_array().into_iter().flatten().filter_map(molang::from_json).collect()
}

impl Refs {
    pub fn parse(d: &J) -> Refs {
        Refs {
            names: d["animations"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect(),
            animate: d["scripts"]["animate"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| match a {
                    J::String(n) => Some((n.clone(), None)),
                    J::Object(o) => o.iter().next().map(|(n, c)| (n.clone(), molang::from_json(c))),
                    _ => None,
                })
                .collect(),
            init: exprs(&d["scripts"]["initialize"]),
            pre: exprs(&d["scripts"]["pre_animation"]),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.animate.is_empty() && self.init.is_empty() && self.pre.is_empty()
    }
}

/// 動かすもの（コントローラーかアニメーション）
#[derive(Clone, Debug)]
pub enum Res {
    C(Arc<Controller>),
    A(Arc<Animation>),
}

/// 種類ごとの、動かすものの並び（短い名前を引いたもの）
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// (動かすもの, 条件)
    pub top: Vec<(Res, Option<Expr>)>,
    /// 短い名前 → 動かすもの（コントローラーの状態の animations から引く）
    pub by_name: Vec<(String, Res)>,
    pub init: Vec<Expr>,
    pub pre: Vec<Expr>,
}

impl Plan {
    pub fn of(r: &Refs) -> Option<Plan> {
        if r.is_empty() {
            return None;
        }
        let l = lib();
        let res = |short: &str| -> Option<Res> {
            let id = r.names.iter().find(|x| x.0 == short).map(|x| x.1.as_str()).unwrap_or(short);
            if let Some(c) = l.controllers.get(id) {
                return Some(Res::C(c.clone()));
            }
            l.animations.get(id).map(|a| Res::A(a.clone()))
        };
        let top: Vec<(Res, Option<Expr>)> = r.animate.iter().filter_map(|(n, c)| Some((res(n)?, c.clone()))).collect();
        let by_name = r.names.iter().filter_map(|(n, _)| Some((n.clone(), res(n)?))).collect();
        if top.is_empty() && r.init.is_empty() && r.pre.is_empty() {
            return None;
        }
        Some(Plan { top, by_name, init: r.init.clone(), pre: r.pre.clone() })
    }
}

/// モブごとの動いている状態（コントローラーの今の状態・アニメーションの経った秒）
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// top の並びと同じ番号: コントローラーの今の状態（アニメーションは使わない）
    pub state: Vec<u16>,
    /// アニメーションの経った秒（top の番号と、状態の中のものは 1000 + 名前の番号）
    pub time: Vec<(u32, f32)>,
    pub started: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_and_animation() {
        let c: J = serde_json::from_str(
            r#"{"initial_state":"default","states":{"default":{"transitions":[{"angry":"q.is_angry"}],"on_exit":["v.x = 1;"]},
                "angry":{"on_entry":["/say hi","@s x:calm"],"transitions":[{"default":"!q.is_angry"}],"animations":["timeline"]}}}"#,
        )
        .unwrap();
        let k = parse_controller(&c).unwrap();
        // 状態の番号は JSON のキーの順（serde_json の順）。名前で引いて確かめる
        let at = |n: &str| k.states.iter().position(|s| s.name == n).unwrap() as u16;
        assert_eq!(k.initial, at("default"));
        assert_eq!(k.states.len(), 2);
        assert_eq!(k.states[at("angry") as usize].on_entry, vec![Act::Cmd("say hi".into()), Act::Event("x:calm".into())]);
        assert_eq!(k.states[at("default") as usize].transitions[0].0, at("angry"));
        let a: J = serde_json::from_str(r#"{"loop":true,"animation_length":2,"timeline":{"1.0":["/say b"],"0.0":["/say a"]}}"#).unwrap();
        let a = parse_animation(&a);
        assert_eq!(a.timeline[0].0, 0.0);
        assert!(a.looping);
    }
}
