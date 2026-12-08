//! N.* の エンティティを探す（Dimension.getEntities・getPlayers・Entity.matches。D 担当）。登録は host/mod.rs の PARTS。
//! EntityQueryOptions を Rust で 1 度に絞る（JS に全部を渡してから絞らない）。返すのは [id, 種類(1 プレイヤー/0), …] だけ。

use super::*;
use crate::game::selector;

fn full(n: &str) -> String {
    if n.contains(':') { n.to_ascii_lowercase() } else { format!("minecraft:{}", n.to_ascii_lowercase()) }
}

fn gm_num(s: &str) -> Option<i32> {
    match s.to_ascii_lowercase().as_str() {
        "survival" => Some(0),
        "creative" => Some(1),
        "adventure" => Some(2),
        "spectator" => Some(3),
        _ => None,
    }
}

fn wrap(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

/// 読んだ EntityQueryOptions
#[derive(Default)]
struct Q {
    types: Vec<String>,
    ex_types: Vec<String>,
    families: Vec<String>,
    ex_families: Vec<String>,
    tags: Vec<String>,
    ex_tags: Vec<String>,
    name: Option<String>,
    ex_names: Vec<String>,
    gm: Option<i32>,
    ex_gm: Vec<i32>,
    min_level: Option<i32>,
    max_level: Option<i32>,
    rot_h: (Option<f32>, Option<f32>),
    rot_v: (Option<f32>, Option<f32>),
    scores: Vec<(String, Option<i32>, Option<i32>, bool)>,
    loc: Option<[f64; 3]>,
    max_d: Option<f64>,
    min_d: Option<f64>,
    volume: Option<[f64; 3]>,
    closest: Option<usize>,
    farthest: Option<usize>,
    players_only: bool,
    /// propertyOptions（独自モブのプロパティ。名前・比べ方・exclude）
    props: Vec<(String, PCmp, bool)>,
}

/// propertyOptions の value
enum PCmp {
    Has,
    Eq(J),
    Ne(J),
    Gt(f64),
    Ge(f64),
    Lt(f64),
    Le(f64),
    Range(f64, f64),
}

type J = serde_json::Value;

impl PCmp {
    fn read(v: Option<Value>) -> PCmp {
        let Some(v) = v.filter(|v| !v.is_undefined() && !v.is_null()) else { return PCmp::Has };
        let j = |v: &Value| -> J {
            if let Some(b) = v.as_bool() {
                J::Bool(b)
            } else if let Some(n) = v.as_number().or_else(|| v.as_int().map(|i| i as f64)) {
                serde_json::json!(n)
            } else if let Some(s) = v.as_string().and_then(|s| s.to_string().ok()) {
                J::String(s)
            } else {
                J::Null
            }
        };
        let Some(o) = v.as_object() else { return PCmp::Eq(j(&v)) };
        let f = |k: &str| o.get::<_, Option<f64>>(k).ok().flatten();
        let has = |k: &str| o.contains_key(k).unwrap_or(false);
        if has("equals") {
            return PCmp::Eq(o.get::<_, Value>("equals").map(|v| j(&v)).unwrap_or(J::Null));
        }
        if has("notEquals") {
            return PCmp::Ne(o.get::<_, Value>("notEquals").map(|v| j(&v)).unwrap_or(J::Null));
        }
        if let (Some(a), Some(b)) = (f("lowerBound"), f("upperBound")) {
            return PCmp::Range(a, b);
        }
        if let Some(x) = f("greaterThanOrEquals") {
            return PCmp::Ge(x);
        }
        if let Some(x) = f("greaterThan") {
            return PCmp::Gt(x);
        }
        if let Some(x) = f("lessThanOrEquals") {
            return PCmp::Le(x);
        }
        if let Some(x) = f("lessThan") {
            return PCmp::Lt(x);
        }
        PCmp::Has
    }
    /// v はプロパティの値（bool・数・enum の名前）。無いプロパティは None
    fn ok(&self, v: Option<J>) -> bool {
        let Some(v) = v else { return false };
        let n = v.as_f64();
        match self {
            PCmp::Has => true,
            PCmp::Eq(x) => eqj(&v, x),
            PCmp::Ne(x) => !eqj(&v, x),
            PCmp::Gt(x) => n.is_some_and(|n| n > *x),
            PCmp::Ge(x) => n.is_some_and(|n| n >= *x),
            PCmp::Lt(x) => n.is_some_and(|n| n < *x),
            PCmp::Le(x) => n.is_some_and(|n| n <= *x),
            PCmp::Range(a, b) => n.is_some_and(|n| n >= *a && n <= *b),
        }
    }
}

fn eqj(a: &J, b: &J) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-6,
        _ => a == b,
    }
}

/// 独自モブのプロパティの値（JSON）
fn prop_of(w: &W, e: Ent, name: &str) -> Option<J> {
    use crate::game::addon_entities::{PKind, PVal};
    let Ent::Mob(r) = e else { return None };
    let m = w.ents.mobs.list.get(&r)?;
    let d = crate::game::mobs::custom::entity(m.def().custom?)?;
    let i = d.prop_index(name)? as usize;
    let v = *m.props.get(i)?;
    Some(match (&d.props[i].kind, v) {
        (PKind::Bool(_), PVal::I(i)) => J::Bool(i != 0),
        (PKind::Enum(names, _), PVal::I(i)) => J::String(names.get(i as usize).cloned().unwrap_or_default()),
        (_, PVal::I(i)) => serde_json::json!(i as f64),
        (_, PVal::F(f)) => serde_json::json!(f as f64),
    })
}

fn strs(o: &Object, k: &str) -> Vec<String> {
    o.get::<_, Option<Vec<String>>>(k).ok().flatten().unwrap_or_default()
}
fn num(o: &Object, k: &str) -> Option<f64> {
    o.get::<_, Option<f64>>(k).ok().flatten()
}
fn vec3(o: &Object, k: &str) -> Option<[f64; 3]> {
    let v: Object = o.get::<_, Option<Object>>(k).ok().flatten()?;
    Some([num(&v, "x")?, num(&v, "y")?, num(&v, "z")?])
}

impl Q {
    fn read(o: &Object) -> Q {
        let mut q = Q::default();
        if let Ok(Some(t)) = o.get::<_, Option<String>>("type") {
            q.types.push(full(&t));
        }
        q.ex_types = strs(o, "excludeTypes").iter().map(|t| full(t)).collect();
        q.families = strs(o, "families");
        q.ex_families = strs(o, "excludeFamilies");
        q.tags = strs(o, "tags");
        q.ex_tags = strs(o, "excludeTags");
        q.name = o.get::<_, Option<String>>("name").ok().flatten();
        q.ex_names = strs(o, "excludeNames");
        q.gm = o.get::<_, Option<String>>("gameMode").ok().flatten().and_then(|g| gm_num(&g));
        q.ex_gm = strs(o, "excludeGameModes").iter().filter_map(|g| gm_num(g)).collect();
        q.min_level = num(o, "minLevel").map(|x| x as i32);
        q.max_level = num(o, "maxLevel").map(|x| x as i32);
        q.rot_h = (num(o, "minHorizontalRotation").map(|x| x as f32), num(o, "maxHorizontalRotation").map(|x| x as f32));
        q.rot_v = (num(o, "minVerticalRotation").map(|x| x as f32), num(o, "maxVerticalRotation").map(|x| x as f32));
        if let Ok(Some(list)) = o.get::<_, Option<Vec<Object>>>("scoreOptions") {
            for s in list {
                let obj = s.get::<_, Option<String>>("objective").ok().flatten().unwrap_or_default();
                let ex = s.get::<_, Option<bool>>("exclude").ok().flatten().unwrap_or(false);
                q.scores.push((obj, num(&s, "minScore").map(|x| x as i32), num(&s, "maxScore").map(|x| x as i32), ex));
            }
        }
        if let Ok(Some(list)) = o.get::<_, Option<Vec<Object>>>("propertyOptions") {
            for p in list {
                let id = p.get::<_, Option<String>>("propertyId").ok().flatten().unwrap_or_default();
                let ex = p.get::<_, Option<bool>>("exclude").ok().flatten().unwrap_or(false);
                q.props.push((id, PCmp::read(p.get::<_, Option<Value>>("value").ok().flatten()), ex));
            }
        }
        q.loc = vec3(o, "location");
        q.max_d = num(o, "maxDistance");
        q.min_d = num(o, "minDistance");
        q.volume = vec3(o, "volume");
        q.closest = num(o, "closest").map(|x| x.max(0.0) as usize);
        q.farthest = num(o, "farthest").map(|x| x.max(0.0) as usize);
        q.players_only = q.types.iter().any(|t| t == "minecraft:player");
        q
    }

    fn ok(&self, w: &W, e: Ent, p: [f64; 3]) -> bool {
        let ty = w.type_id(e);
        if self.types.iter().any(|t| t != ty) || self.ex_types.iter().any(|t| t == ty) {
            return false;
        }
        if let Some(l) = self.loc {
            let d2: f64 = (0..3).map(|i| (p[i] - l[i]).powi(2)).sum();
            if self.max_d.is_some_and(|r| d2 > r * r) || self.min_d.is_some_and(|r| d2 < r * r) {
                return false;
            }
            if let Some(v) = self.volume {
                // セレクタの dx dy dz と同じ（ブロックの升で）
                for i in 0..3 {
                    let (lo, hi) = if v[i] >= 0.0 { (l[i], l[i] + v[i] + 1.0) } else { (l[i] + v[i], l[i] + 1.0) };
                    if p[i] < lo.floor() || p[i] >= hi.floor().max(lo.floor() + 1.0) {
                        return false;
                    }
                }
            }
        }
        let player = match e {
            Ent::Player(c) => w.sessions.get(&c),
            _ => None,
        };
        if self.name.is_some() || !self.ex_names.is_empty() {
            let n = match (e, player) {
                (_, Some(s)) => s.identity.display_name.clone(),
                (Ent::Mob(r), _) => w.ents.mobs.list.get(&r).and_then(|m| m.name.clone()).unwrap_or_default(),
                _ => String::new(),
            };
            if self.name.as_ref().is_some_and(|x| *x != n) || self.ex_names.contains(&n) {
                return false;
            }
        }
        if !self.families.is_empty() || !self.ex_families.is_empty() {
            let has = |f: &String| match e {
                Ent::Mob(r) => w.ents.mobs.list.get(&r).is_some_and(|m| m.def().families.iter().any(|x| x == f)),
                Ent::Player(_) => f == "player" || f == "mob",
                Ent::Item(_) => f == "item" || f == "inanimate",
                Ent::Proj(_) => f == "arrow" || f == "projectile" || f == "inanimate",
            };
            if !self.families.iter().all(has) || self.ex_families.iter().any(has) {
                return false;
            }
        }
        if !self.tags.is_empty() || !self.ex_tags.is_empty() {
            // 写さずに見る（前は 1 体ごとに札の Vec<String> を作り直していた。Earth は札つきの探しが多い）
            let ok = |tags: &[String]| self.tags.iter().all(|t| tags.contains(t)) && !self.ex_tags.iter().any(|t| tags.contains(t));
            let pass = match e {
                Ent::Player(_) => ok(player.map(|s| s.extra.tags.as_slice()).unwrap_or(&[])),
                Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => ok(w.shared.ws.entity_tags.lock().unwrap().get(&r).map(|v| v.as_slice()).unwrap_or(&[])),
            };
            if !pass {
                return false;
            }
        }
        if self.gm.is_some() || !self.ex_gm.is_empty() {
            let Some(s) = player else { return false };
            let m = match if s.game_mode == 5 { w.shared.config.gamemode } else { s.game_mode } {
                6 => 3,
                m => m,
            };
            if self.gm.is_some_and(|g| g != m) || self.ex_gm.contains(&m) {
                return false;
            }
        }
        if self.min_level.is_some() || self.max_level.is_some() {
            let Some(s) = player else { return false };
            let lv = s.body.level().0;
            if self.min_level.is_some_and(|l| lv < l) || self.max_level.is_some_and(|l| lv > l) {
                return false;
            }
        }
        if self.rot_h != (None, None) || self.rot_v != (None, None) {
            let [yaw, pitch] = w.rot(e);
            let inr = |v: f32, (lo, hi): (Option<f32>, Option<f32>)| {
                let v = wrap(v);
                lo.is_none_or(|lo| v >= wrap(lo)) && hi.is_none_or(|hi| v <= wrap(hi))
            };
            if !inr(yaw, self.rot_h) || !inr(pitch, self.rot_v) {
                return false;
            }
        }
        // BDS 1.26.66 で撮った（12/8 ent-probe）: プロパティの無いもの（プレイヤー・無い名前）は exclude でも外れる。
        // exclude は比べて当たったものを外す。範囲は両端を含む
        for (id, cmp, ex) in &self.props {
            let Some(v) = prop_of(w, e, id) else { return false };
            if cmp.ok(Some(v)) == *ex {
                return false;
            }
        }
        if !self.scores.is_empty() {
            let key = w.score_key(e);
            let sb = w.shared.ws.scoreboard.lock().unwrap();
            for (obj, lo, hi, ex) in &self.scores {
                let v = sb.objective(obj).and_then(|o| o.scores.get(&key)).copied();
                let inr = v.is_some_and(|v| lo.is_none_or(|l| v >= l) && hi.is_none_or(|h| v <= h));
                if inr == *ex {
                    return false;
                }
            }
        }
        true
    }
}

fn pid(rid: u64) -> Option<String> {
    st(|s| s.id_of.get(&rid).cloned()).flatten()
}

fn run<'js>(c: &Ctx<'js>, dim: i32, o: &Object<'js>) -> Result<Value<'js>> {
    let q = Q::read(o);
    let r = with_w(|w| {
        let mut hit: Vec<(f64, String, u8)> = vec![];
        let dist = |p: [f64; 3]| q.loc.map(|l| (0..3).map(|i| (p[i] - l[i]).powi(2)).sum::<f64>()).unwrap_or(0.0);
        for (&cn, s) in w.sessions.iter() {
            if s.state != State::InGame || (dim >= 0 && s.dim != dim) {
                continue;
            }
            let p = [s.position[0] as f64, s.position[1] as f64 - 1.62, s.position[2] as f64];
            if q.ok(w, Ent::Player(cn), p) {
                if let Some(id) = pid(s.runtime_id) {
                    hit.push((dist(p), id, 1));
                }
            }
        }
        if !q.players_only {
            for m in w.ents.mobs.list.values() {
                if m.dead.is_some() || (dim >= 0 && m.dim != dim) {
                    continue;
                }
                let p = [m.pos[0] as f64, m.pos[1] as f64, m.pos[2] as f64];
                if q.ok(w, Ent::Mob(m.rid), p) {
                    hit.push((dist(p), m.rid.to_string(), 0));
                }
            }
            for i in w.ents.items.values() {
                if dim >= 0 && i.dim != dim {
                    continue;
                }
                let p = [i.pos[0] as f64, i.pos[1] as f64, i.pos[2] as f64];
                if q.ok(w, Ent::Item(i.rid), p) {
                    hit.push((dist(p), i.rid.to_string(), 0));
                }
            }
            for r in w.ents.mobs.proj_ids() {
                let Some(pv) = w.ents.mobs.proj(r) else { continue };
                if dim >= 0 && pv.dim != dim {
                    continue;
                }
                let p = [pv.pos[0] as f64, pv.pos[1] as f64, pv.pos[2] as f64];
                if q.ok(w, Ent::Proj(r), p) {
                    hit.push((dist(p), r.to_string(), 0));
                }
            }
        }
        if q.loc.is_some() && (q.closest.is_some() || q.farthest.is_some()) {
            hit.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let Some(n) = q.farthest {
                hit.reverse();
                hit.truncate(n);
            } else if let Some(n) = q.closest {
                hit.truncate(n);
            }
        }
        hit
    })
    .unwrap_or_default();
    let a = rquickjs::Array::new(c.clone())?;
    for (i, (_, id, k)) in r.into_iter().enumerate() {
        a.set(i * 2, id)?;
        a.set(i * 2 + 1, k as i32)?;
    }
    Ok(a.into_value())
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, _p: &Pk) -> Result<()> {
    // 探す（dim が負なら全部の次元）→ [id, 種類, id, 種類, …]
    o.set("query", Function::new(ctx.clone(), |c: Ctx<'js>, dim: f64, opts: Object<'js>| -> Result<Value<'js>> { run(&c, dim as i32, &opts) })?)?;
    // 1 つが合うか（Entity.matches）
    o.set(
        "ematch",
        Function::new(ctx.clone(), |id: String, opts: Object<'js>| -> bool {
            let q = Q::read(&opts);
            with_w(|w| {
                let e = target(w, &id)?;
                let p = w.feet(e)?;
                Some(q.ok(w, e, p))
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    let _ = selector::parse; // セレクタと同じ考え（selector.rs の matches）
    Ok(())
}
