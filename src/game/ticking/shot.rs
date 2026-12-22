//! 飛び道具が当たったブロックが壊れる・火がつく（mobs/arrows.rs・thrown.rs が溜めた分を、ブロックの更新のところで動かす）。
//! - 飾り壺・コーラスの花は、矢・雪玉などで割れる（gamerule projectilescanbreakblocks が true のとき。12/22 BDS 1.26.70.3 で
//!   true/false を比べた: 矢でも雪玉でも、壺はレンガ 4・コーラスの花は 1 個）
//! - 火のついた矢は、消えている焚き火に火をつける（同じ試験。ルールに関係なくつく）
use super::*;
use crate::game::blocks::state::{self, V};
use std::sync::Mutex;

/// 当たった所（次元, 位置, 火がついているか）
static HITS: Mutex<Vec<(i32, [i32; 3], bool)>> = Mutex::new(Vec::new());

/// 飛び道具がブロックに当たった。関係のあるブロックだけ溜める
pub fn hit(shared: &Shared, dim: i32, p: [i32; 3], rid: u32, flame: bool) {
    let n = state::short(&shared.blocks, rid);
    let fire = flame && matches!(n, "campfire" | "soul_campfire");
    if !(fire || matches!(n, "decorated_pot" | "chorus_flower")) {
        return;
    }
    if let Ok(mut v) = HITS.lock() {
        if v.len() < 1000 {
            v.push((dim, p, flame));
        }
    }
}

pub fn tick(tk: &mut Tk) {
    let d = tk.w.dim;
    let mine: Vec<([i32; 3], bool)> = match HITS.lock() {
        Ok(mut v) if !v.is_empty() => {
            let (m, rest): (Vec<_>, Vec<_>) = v.drain(..).partition(|x| x.0 == d);
            *v = rest;
            m.into_iter().map(|x| (x.1, x.2)).collect()
        }
        _ => return,
    };
    let breaks = tk.sh.body.gamerules.bool("projectilescanbreakblocks");
    for (p, flame) in mine {
        let old = tk.get(p);
        let n = state::short(&tk.sh.blocks, old).to_string();
        match n.as_str() {
            "campfire" | "soul_campfire" if flame => {
                let r = state::set(&tk.sh.blocks, old, &[("extinguished", V::B(false))]);
                if r != old && tk.set(p, r) {
                    tk.sound("fire.ignite", p);
                }
            }
            "decorated_pot" if breaks => {
                let sherds: Vec<String> = match tk.w.block_entity(p, &tk.sh.blocks, tk.sh.fallback_block).as_ref().and_then(|be| be.get("sherds")) {
                    Some(crate::proto::nbt::Value::List(_, l)) => l.iter().map(|v| if let crate::proto::nbt::Value::String(n) = v { n.clone() } else { String::new() }).collect(),
                    _ => vec![],
                };
                let mut drops = vec![];
                if tk.sh.body.gamerules.bool("dotiledrops") {
                    for i in 0..4 {
                        let n = sherds.get(i).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| "minecraft:brick".into());
                        if let Some(info) = tk.sh.tables.by_name(&n) {
                            drops.push(Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 });
                        }
                    }
                }
                if !tk.set(p, tk.k.air) {
                    continue;
                }
                tk.level_event(2001, p, old as i32);
                // 中に入れた物も落とす
                super::super::blocks::broken(tk.sessions, tk.sh, p, old, false, None, &mut drops, tk.out, tk.ents, tk.rng);
                tk.forget();
                for st in drops {
                    tk.drop_item(p, st);
                }
            }
            "chorus_flower" if breaks => {
                if !tk.set(p, tk.k.air) {
                    continue;
                }
                tk.level_event(2001, p, old as i32);
                if let (true, Some(info)) = (tk.sh.body.gamerules.bool("dotiledrops"), tk.sh.tables.by_name("minecraft:chorus_flower")) {
                    let st = Stack { id: info.id, meta: 0, count: 1, block_rid: tk.sh.tables.item_block("minecraft:chorus_flower", 0), nbt: None, stack_id: 0 };
                    tk.drop_item(p, st);
                }
            }
            _ => {}
        }
    }
}
