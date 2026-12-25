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
    namespaces: Vec<String>,
    ex_namespaces: Vec<String>,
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
pub(crate) fn prop_of(w: &W, e: Ent, name: &str) -> Option<J> {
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

thread_local! {
    /// QuickJS の文脈 → その文脈の Object.prototype（register のとき、アドオンが動く前に覚える）
    static OBJ_PROTO: std::cell::RefCell<std::collections::HashMap<usize, usize>> = std::cell::RefCell::new(std::collections::HashMap::new());
    /// いま読んでいる EntityQueryOptions に自分で持っている名前（ふつうの物のときだけ。None なら全部の名前を読む）
    static PRESENT: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// EntityQueryOptions の名前は 30 近くあり、前は無い名前も 1 つずつ get していた（1 回 4〜5 µs）。
/// ふつうの物（Proxy などでなく、prototype が Object.prototype か null）なら、自分の名前の一覧を 1 回で取り、
/// 無い名前は get しない（無い名前の get は undefined なので結果は同じ。getter のある名前は今まで通り get する）
fn with_present<R>(o: &Object, f: impl FnOnce() -> R) -> R {
    let raw = o.as_raw();
    // SAFETY: o は生きている JS の物
    let plain = unsafe { rquickjs::qjs::JS_GetClassID(raw) } == 1
        && match o.get_prototype() {
            None => true,
            Some(p) => {
                // SAFETY: p は生きている JS の物（ポインタを比べるだけ）
                let pp = unsafe { rquickjs::qjs::JS_VALUE_GET_PTR(p.as_raw()) } as usize;
                let cx = o.ctx().as_raw().as_ptr() as usize;
                OBJ_PROTO.with(|m| m.borrow().get(&cx) == Some(&pp))
            }
        };
    let list = if plain { Some(o.own_keys::<String>(rquickjs::object::Filter::new().string()).filter_map(|k| k.ok()).collect::<Vec<_>>()) } else { None };
    let prev = PRESENT.with(|p| p.replace(list));
    let r = f();
    PRESENT.with(|p| *p.borrow_mut() = prev);
    r
}
/// この文脈の Object.prototype を覚える（アドオンが動く前。with_present がふつうの物かを見るのに使う）
fn remember_obj_proto(ctx: &Ctx) {
    if let Ok(op) = ctx.globals().get::<_, Object>("Object").and_then(|c| c.get::<_, Object>("prototype")) {
        // SAFETY: ポインタを覚えるだけ（Object.prototype は文脈が生きている間ずっと生きている）
        let pp = unsafe { rquickjs::qjs::JS_VALUE_GET_PTR(op.as_raw()) } as usize;
        OBJ_PROTO.with(|m| m.borrow_mut().insert(ctx.as_raw().as_ptr() as usize, pp));
    }
}
fn present(k: &str) -> bool {
    PRESENT.with(|p| p.borrow().as_ref().is_none_or(|l| l.iter().any(|x| x == k)))
}

fn strs(o: &Object, k: &str) -> Vec<String> {
    if !present(k) {
        return vec![];
    }
    o.get::<_, Option<Vec<String>>>(k).ok().flatten().unwrap_or_default()
}
fn num(o: &Object, k: &str) -> Option<f64> {
    o.get::<_, Option<f64>>(k).ok().flatten()
}
/// 上の段の名前（present を見る）
fn num_top(o: &Object, k: &str) -> Option<f64> {
    if !present(k) {
        return None;
    }
    num(o, k)
}
fn opt_str(o: &Object, k: &str) -> Option<String> {
    if !present(k) {
        return None;
    }
    o.get::<_, Option<String>>(k).ok().flatten()
}
fn vec3(o: &Object, k: &str) -> Option<[f64; 3]> {
    if !present(k) {
        return None;
    }
    let v: Object = o.get::<_, Option<Object>>(k).ok().flatten()?;
    Some([num(&v, "x")?, num(&v, "y")?, num(&v, "z")?])
}

impl Q {
    fn read(o: &Object) -> Q {
        with_present(o, || Q::read_in(o))
    }
    fn read_in(o: &Object) -> Q {
        let mut q = Q::default();
        if let Some(t) = opt_str(o, "type") {
            q.types.push(full(&t));
        }
        q.ex_types = strs(o, "excludeTypes").iter().map(|t| full(t)).collect();
        q.families = strs(o, "families");
        q.ex_families = strs(o, "excludeFamilies");
        q.tags = strs(o, "tags");
        q.ex_tags = strs(o, "excludeTags");
        q.namespaces = strs(o, "namespaces");
        q.ex_namespaces = strs(o, "excludeNamespaces");
        q.name = opt_str(o, "name");
        q.ex_names = strs(o, "excludeNames");
        q.gm = opt_str(o, "gameMode").and_then(|g| gm_num(&g));
        q.ex_gm = strs(o, "excludeGameModes").iter().filter_map(|g| gm_num(g)).collect();
        q.min_level = num_top(o, "minLevel").map(|x| x as i32);
        q.max_level = num_top(o, "maxLevel").map(|x| x as i32);
        q.rot_h = (num_top(o, "minHorizontalRotation").map(|x| x as f32), num_top(o, "maxHorizontalRotation").map(|x| x as f32));
        q.rot_v = (num_top(o, "minVerticalRotation").map(|x| x as f32), num_top(o, "maxVerticalRotation").map(|x| x as f32));
        if let Some(list) = present("scoreOptions").then(|| o.get::<_, Option<Vec<Object>>>("scoreOptions").ok().flatten()).flatten() {
            for s in list {
                let obj = s.get::<_, Option<String>>("objective").ok().flatten().unwrap_or_default();
                let ex = s.get::<_, Option<bool>>("exclude").ok().flatten().unwrap_or(false);
                q.scores.push((obj, num(&s, "minScore").map(|x| x as i32), num(&s, "maxScore").map(|x| x as i32), ex));
            }
        }
        if let Some(list) = present("propertyOptions").then(|| o.get::<_, Option<Vec<Object>>>("propertyOptions").ok().flatten()).flatten() {
            for p in list {
                let id = p.get::<_, Option<String>>("propertyId").ok().flatten().unwrap_or_default();
                let ex = p.get::<_, Option<bool>>("exclude").ok().flatten().unwrap_or(false);
                q.props.push((id, PCmp::read(p.get::<_, Option<Value>>("value").ok().flatten()), ex));
            }
        }
        q.loc = vec3(o, "location");
        q.max_d = num_top(o, "maxDistance");
        q.min_d = num_top(o, "minDistance");
        q.volume = vec3(o, "volume");
        q.closest = num_top(o, "closest").map(|x| x.max(0.0) as usize);
        q.farthest = num_top(o, "farthest").map(|x| x.max(0.0) as usize);
        q.players_only = q.types.iter().any(|t| t == "minecraft:player");
        q
    }

    /// 経験値オーブが合うことがあるか（種類・家族・人だけの条件・タグ）。tagged = タグの付いたオーブがある
    fn may_orb(&self, tagged: bool) -> bool {
        let id = crate::game::xp::ORB_ID;
        self.types.iter().all(|t| t == id)
            && !self.ex_types.iter().any(|t| t == id)
            && self.families.iter().all(|f| f == "inanimate")
            && (tagged || self.tags.iter().all(|t| t.is_empty()))
    }

    fn ok(&self, w: &W, e: Ent, p: [f64; 3]) -> bool {
        let ty = w.type_id(e);
        if self.types.iter().any(|t| t != ty) || self.ex_types.iter().any(|t| t == ty) {
            return false;
        }
        if !self.namespaces.is_empty() || !self.ex_namespaces.is_empty() {
            let ns = ty.split(':').next().unwrap_or("");
            if (!self.namespaces.is_empty() && !self.namespaces.iter().any(|n| n == ns)) || self.ex_namespaces.iter().any(|n| n == ns) {
                return false;
            }
        }
        if let Some(l) = self.loc {
            let d2: f64 = (0..3).map(|i| (p[i] - l[i]).powi(2)).sum();
            if self.max_d.is_some_and(|r| d2 > r * r) || self.min_d.is_some_and(|r| d2 < r * r) {
                return false;
            }
            if let Some(v) = self.volume {
                // location から volume + 1 までの箱と、体の当たり箱が重なるか（BDS 1.26.70.3: 幅 0.5 の防具立てを x=10.5 に置いて
                // location.x を動かすと 9.5〜10.74 で当たる。升に切り捨てず、足の点ではなく箱で見る）。
                // getEntitiesAtBlockLocation も同じ（隣の升へはみ出した牛も返る）
                let (wd, ht) = match e {
                    Ent::Mob(r) => w.ents.mobs.list.get(&r).map(|m| (m.def().width * m.scale(), m.def().height * m.scale())).unwrap_or((0.0, 0.0)),
                    Ent::Player(_) => (0.6, 1.8),
                    Ent::Item(_) => (0.25, 0.25),
                    Ent::Proj(r) => w.ents.proj(r).map(|p| p.body()).unwrap_or((0.25, 0.25)),
                };
                let (hw, ht) = (wd as f64 / 2.0, ht as f64);
                for i in 0..3 {
                    let (lo, hi) = if v[i] >= 0.0 { (l[i], l[i] + v[i] + 1.0) } else { (l[i] + v[i], l[i] + 1.0) };
                    let (a, b) = if i == 1 { (p[1], p[1] + ht) } else { (p[i] - hw, p[i] + hw) };
                    if b < lo || a > hi {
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
            // 物・飛び道具は名前を持たない（"" とも等しくない。BDS 1.26.70.3）
            let n = match (e, player) {
                (_, Some(s)) => Some(s.identity.display_name.clone()),
                (Ent::Mob(r), _) => Some(w.ents.mobs.list.get(&r).and_then(|m| m.name.clone()).unwrap_or_default()),
                (Ent::Proj(r), _) if w.ents.proj(r).is_some_and(|p| p.blank_name()) => Some(String::new()),
                _ => None,
            };
            if (self.name.is_some() && self.name != n) || n.is_some_and(|n| self.ex_names.contains(&n)) {
                return false;
            }
        }
        if !self.families.is_empty() || !self.ex_families.is_empty() {
            let has = |f: &String| match e {
                Ent::Mob(r) => w.ents.mobs.list.get(&r).is_some_and(|m| m.has_family(f)),
                // プレイヤーは player だけ・落ちている物はどの家族でもない（BDS 1.26.70.3）
                Ent::Player(_) => f == "player",
                Ent::Item(_) => false,
                Ent::Proj(r) => w.ents.proj(r).is_some_and(|p| p.has_family(f)),
            };
            if !self.families.iter().all(has) || self.ex_families.iter().any(has) {
                return false;
            }
        }
        if !self.tags.is_empty() || !self.ex_tags.is_empty() {
            // 写さずに見る（前は 1 体ごとに札の Vec<String> を作り直していた。Earth は札つきの探しが多い）
            // "" は「札が 1 つも無い」（BDS 1.26.70.3。セレクタの tag= と同じ）
            let has = |tags: &[String], t: &String| if t.is_empty() { tags.is_empty() } else { tags.contains(t) };
            let ok = |tags: &[String]| self.tags.iter().all(|t| has(tags, t)) && !self.ex_tags.iter().any(|t| has(tags, t));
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
                // 点の無いもの・無い目標は、exclude でも当たらない（BDS 1.26.70.3）
                let Some(v) = v else { return false };
                let inr = lo.is_none_or(|l| v >= l) && hi.is_none_or(|h| v <= h);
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
    let mut q = Q::read(o);
    // 位置を書かずに距離・箱・近い順だけを書くと、原点 (0, 0, 0) から数える（BDS 1.26.70.3。Entity.matches は距離を見ない）
    if q.loc.is_none() && (q.max_d.is_some() || q.min_d.is_some() || q.volume.is_some() || q.closest.is_some() || q.farthest.is_some()) {
        q.loc = Some([0.0; 3]);
    }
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
                // 倒れた瞬間（体力 0。倒れる処理はモブの tick）から出ない（BDS 1.26.70.3 12/24。前は倒した tick の間だけ残っていた）
                if m.dead.is_some() || m.health <= 0.0 || (dim >= 0 && m.dim != dim) {
                    continue;
                }
                let p = [m.pos[0] as f64, (m.pos[1] - m.base_off()) as f64, m.pos[2] as f64];
                if q.ok(w, Ent::Mob(m.rid), p) {
                    hit.push((dist(p), m.rid.to_string(), 0));
                }
            }
            for i in w.ents.items.values() {
                if dim >= 0 && i.dim != dim {
                    continue;
                }
                let p = [i.pos[0] as f64, (i.pos[1] - crate::game::entities::ITEM_HALF) as f64, i.pos[2] as f64];
                if q.ok(w, Ent::Item(i.rid), p) {
                    hit.push((dist(p), i.rid.to_string(), 0));
                }
            }
            for r in w.ents.mobs.proj_ids() {
                let Some(pv) = w.ents.proj(r) else { continue };
                if dim >= 0 && pv.dim != dim {
                    continue;
                }
                let p = [pv.pos[0] as f64, pv.pos[1] as f64, pv.pos[2] as f64];
                if q.ok(w, Ent::Proj(r), p) {
                    hit.push((dist(p), r.to_string(), 0));
                }
            }
        }
        // 経験値オーブ（BDS 1.26.70.3 12/23・bp/OpVa）。何百個にもなるので、合わないと分かるときは回さず、距離を先に見る
        if !q.players_only && q.may_orb(w.ents.orbs.list.any_tagged()) {
            for o in w.ents.orbs.list.values() {
                if dim >= 0 && o.dim != dim {
                    continue;
                }
                let p = o.pos.map(|v| v as f64);
                let d = dist(p);
                if q.max_d.is_some_and(|r| d > r * r) {
                    continue;
                }
                if q.ok(w, Ent::Proj(o.rid), p) {
                    hit.push((d, o.rid.to_string(), 0));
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
    remember_obj_proto(ctx);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read_js(src: &str) -> (Vec<String>, Vec<String>, Option<f64>, Option<[f64; 3]>) {
        let rt = rquickjs::Runtime::new().unwrap();
        let cx = rquickjs::Context::full(&rt).unwrap();
        cx.with(|ctx| {
            remember_obj_proto(&ctx);
            let o: Object = ctx.eval(src).unwrap();
            let q = Q::read(&o);
            (q.types, q.tags, q.max_d, q.loc)
        })
    }

    #[test]
    fn query_opts_plain_and_others() {
        // ふつうの物: ある名前だけ読む（結果は全部 get したときと同じ）
        let (t, tags, d, l) = read_js("({ type: 'player', tags: ['a'], maxDistance: 5, location: { x: 1, y: 2, z: 3 } })");
        assert_eq!(t, vec!["minecraft:player".to_string()]);
        assert_eq!(tags, vec!["a".to_string()]);
        assert_eq!(d, Some(5.0));
        assert_eq!(l, Some([1.0, 2.0, 3.0]));
        // 数えない名前（defineProperty の既定）も読む
        let (_, tags, ..) = read_js("(() => { const o = {}; Object.defineProperty(o, 'tags', { value: ['h'] }); return o; })()");
        assert_eq!(tags, vec!["h".to_string()]);
        // getter も今まで通り呼ぶ
        let (_, _, d, _) = read_js("({ get maxDistance() { return 7; } })");
        assert_eq!(d, Some(7.0));
        // prototype から受け継いだ名前（ふつうの物ではない）は全部の名前を get して読む
        let (_, tags, ..) = read_js("Object.create({ tags: ['p'] })");
        assert_eq!(tags, vec!["p".to_string()]);
        // Proxy も全部の名前を get する
        let (t, ..) = read_js("new Proxy({}, { get: (o, k) => (k === 'type' ? 'zombie' : undefined) })");
        assert_eq!(t, vec!["minecraft:zombie".to_string()]);
        // prototype が null の物
        let (_, _, d, _) = read_js("Object.assign(Object.create(null), { maxDistance: 3 })");
        assert_eq!(d, Some(3.0));
        // 読み終えたら元に戻る（外の読みに残らない）
        assert!(present("anything"));
    }
}
