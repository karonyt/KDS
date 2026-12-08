//! セレクタ（@s @a @p @r @e と名前）。引数: x y z r rm dx dy dz name type c m l lm tag family rx rxm ry rym scores hasitem。
//! 探すのは入っているプレイヤーと、落ちている物（Entities.items）と、モブ（Entities.mobs）だけ。ワールドのブロックは見ない。

use super::cmd_parse::{in_range, range_i, split_coords, split_top, unquote, CoordKind};
use super::commands::{Ctx, Ent, W};

#[derive(Clone, Debug)]
pub struct HasItem {
    pub item: String,
    pub data: Option<u32>,
    pub quantity: Option<((Option<i32>, Option<i32>), bool)>,
    pub location: Option<String>,
    pub slot: Option<(Option<i32>, Option<i32>)>,
}

#[derive(Clone, Debug, Default)]
pub struct SelArgs {
    pub x: Option<(f64, bool)>,
    pub y: Option<(f64, bool)>,
    pub z: Option<(f64, bool)>,
    pub r: Option<f64>,
    pub rm: Option<f64>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    pub dz: Option<f64>,
    pub names: Vec<(String, bool)>,
    pub types: Vec<(String, bool)>,
    pub tags: Vec<(String, bool)>,
    pub families: Vec<(String, bool)>,
    pub c: Option<i32>,
    pub m: Vec<(i32, bool)>,
    pub l: Option<i32>,
    pub lm: Option<i32>,
    pub rx: Option<f32>,
    pub rxm: Option<f32>,
    pub ry: Option<f32>,
    pub rym: Option<f32>,
    pub scores: Vec<(String, (Option<i32>, Option<i32>), bool)>,
    pub hasitem: Vec<HasItem>,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// @s @a @p @r @e と引数
    Sel(char, SelArgs),
    /// プレイヤーの名前（スコアボードでは偽プレイヤーの名前にもなる）
    Name(String),
}

/// 失敗は翻訳キーと引数。
pub type SelErr = (&'static str, Vec<String>);

/// 種類の一覧にある実体か（AvailableActorIdentifiers の idlist。独自の実体を足したもの）
pub fn known_entity_type(id: &str) -> bool {
    use std::collections::HashSet;
    use std::sync::OnceLock;
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    let set = SET.get_or_init(|| {
        let mut out = HashSet::new();
        let pk = super::addon::actor_identifiers_packet();
        // packet(119, body): 先頭の番号（varint）を飛ばして NBT を読む
        let mut r = crate::proto::io::Reader::new(&pk);
        let _ = r.varu32();
        if let Ok(root) = crate::proto::nbt::read_compound(&mut r, crate::proto::nbt::Enc::Network) {
            if let Some(crate::proto::nbt::Value::List(_, list)) = root.get("idlist") {
                for v in list {
                    if let crate::proto::nbt::Value::Compound(c) = v {
                        if let Some(i) = c.str("id") {
                            out.insert(i.to_string());
                        }
                    }
                }
            }
        }
        out
    });
    // 一覧を読めなければ止めない
    set.is_empty() || set.contains(id)
}

fn neg(v: &str) -> (String, bool) {
    match v.strip_prefix('!') {
        Some(r) => (unquote(r), true),
        None => (unquote(v), false),
    }
}

fn gm_of(s: &str) -> Option<i32> {
    Some(match s {
        "0" | "s" | "survival" => 0,
        "1" | "c" | "creative" => 1,
        "2" | "a" | "adventure" => 2,
        "6" | "spectator" => 6,
        "d" | "default" | "5" => 5,
        _ => return None,
    })
}

fn parse_hasitem(s: &str) -> Option<Vec<HasItem>> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        let mut out = vec![];
        for p in split_top(inner) {
            out.extend(parse_hasitem(&p)?);
        }
        return Some(out);
    }
    let inner = s.strip_prefix('{')?.strip_suffix('}')?;
    let mut h = HasItem { item: String::new(), data: None, quantity: None, location: None, slot: None };
    for kv in split_top(inner) {
        let (k, v) = kv.split_once('=')?;
        let v = v.trim();
        match k.trim() {
            "item" => h.item = unquote(v),
            "data" => h.data = v.parse().ok(),
            "quantity" => {
                let (v, n) = match v.strip_prefix('!') {
                    Some(r) => (r, true),
                    None => (v, false),
                };
                h.quantity = Some((range_i(v)?, n));
            }
            "location" => h.location = Some(unquote(v)),
            "slot" => h.slot = Some(range_i(v)?),
            _ => return None,
        }
    }
    if h.item.is_empty() {
        return None;
    }
    if !h.item.contains(':') {
        h.item = format!("minecraft:{}", h.item);
    }
    Some(vec![h])
}

/// "@a[r=5]" や名前を読む。
pub fn parse(s: &str) -> Result<Target, SelErr> {
    let s = s.trim();
    let Some(rest) = s.strip_prefix('@') else {
        if s.is_empty() {
            return Err(("commands.generic.player.notFound", vec![]));
        }
        return Ok(Target::Name(unquote(s)));
    };
    let mut ch = rest.chars();
    let kind = ch.next().ok_or(("commands.generic.syntax", vec![]))?;
    if !matches!(kind, 's' | 'a' | 'p' | 'r' | 'e') {
        return Err(("commands.generic.syntax", vec![String::new(), s.to_string(), String::new()]));
    }
    let after = ch.as_str().trim();
    let mut a = SelArgs::default();
    if after.is_empty() {
        return Ok(Target::Sel(kind, a));
    }
    let inner = after.strip_prefix('[').and_then(|r| r.strip_suffix(']')).ok_or(("commands.generic.syntax", vec![String::new(), s.to_string(), String::new()]))?;
    let bad = |k: &str| ("commands.generic.parameter.invalid", vec![k.to_string()]);
    for kv in split_top(inner) {
        let Some((k, v)) = kv.split_once('=') else { return Err(bad(&kv)) };
        let (k, v) = (k.trim(), v.trim());
        let f = |v: &str| v.parse::<f64>().map_err(|_| ("commands.generic.num.invalid", vec![v.to_string()]));
        let coord = |v: &str| -> Result<(f64, bool), SelErr> {
            match split_coords(v).as_deref() {
                Some([c]) if c.kind != CoordKind::Local => Ok((c.v, c.kind == CoordKind::Rel)),
                _ => Err(("commands.generic.num.invalid", vec![v.to_string()])),
            }
        };
        match k {
            "x" => a.x = Some(coord(v)?),
            "y" => a.y = Some(coord(v)?),
            "z" => a.z = Some(coord(v)?),
            "r" => a.r = Some(f(v)?),
            "rm" => a.rm = Some(f(v)?),
            "dx" => a.dx = Some(f(v)?),
            "dy" => a.dy = Some(f(v)?),
            "dz" => a.dz = Some(f(v)?),
            "name" => a.names.push(neg(v)),
            "type" => {
                let (mut t, n) = neg(v);
                if !t.contains(':') {
                    t = format!("minecraft:{t}");
                }
                // 知らない種類は読みの段で構文の誤り（BDS 1.26.66: Syntax error: Unexpected "minecraft:nope_nothing": at "l @e[type=>>minecraft:nope_nothing<<]"。12/8 cc-probe）。
                // 引数はこのセレクタの中の [前, その語, 後]（commands.rs targets が行全体の位置に直す）
                if !known_entity_type(&t) {
                    let raw = v.trim_start_matches('!').trim();
                    let at = s.find(&format!("={v}")).map(|i| i + 1 + (v.len() - v.trim_start_matches('!').len())).or_else(|| s.find(raw)).unwrap_or(0);
                    return Err(("commands.generic.syntax", vec![s[..at].to_string(), raw.to_string(), s.get(at + raw.len()..).unwrap_or("").to_string()]));
                }
                // BDS と同じ別名（村人は villager_v2 として動いている）
                if t == "minecraft:villager" || t == "minecraft:zombie_villager" {
                    t.push_str("_v2");
                }
                a.types.push((t, n));
            }
            "tag" => a.tags.push(neg(v)),
            "family" => a.families.push(neg(v)),
            "c" => a.c = Some(v.parse().map_err(|_| ("commands.generic.num.invalid", vec![v.to_string()]))?),
            "m" => {
                let (g, n) = neg(v);
                a.m.push((gm_of(&g).ok_or(("commands.gamemode.fail.invalid", vec![g.clone()]))?, n));
            }
            "l" => a.l = v.parse().ok(),
            "lm" => a.lm = v.parse().ok(),
            "rx" => a.rx = v.parse().ok(),
            "rxm" => a.rxm = v.parse().ok(),
            "ry" => a.ry = v.parse().ok(),
            "rym" => a.rym = v.parse().ok(),
            "scores" => {
                let inner = v.strip_prefix('{').and_then(|r| r.strip_suffix('}')).ok_or(bad(k))?;
                for s in split_top(inner) {
                    let (o, r) = s.split_once('=').ok_or(bad(k))?;
                    let (r, n) = match r.trim().strip_prefix('!') {
                        Some(x) => (x, true),
                        None => (r.trim(), false),
                    };
                    a.scores.push((unquote(o), range_i(r).ok_or(bad(k))?, n));
                }
            }
            "hasitem" => a.hasitem = parse_hasitem(v).ok_or(bad(k))?,
            _ => return Err(bad(k)),
        }
    }
    if a.r.is_some_and(|r| r < 0.0) || a.rm.is_some_and(|r| r < 0.0) {
        return Err(("commands.generic.radiusNegative", vec![]));
    }
    Ok(Target::Sel(kind, a))
}

/// 角度の差を -180〜180 に。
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

fn rot_in(v: f32, lo: Option<f32>, hi: Option<f32>) -> bool {
    let v = wrap(v);
    match (lo, hi) {
        (None, None) => true,
        (Some(lo), None) => v >= wrap(lo),
        (None, Some(hi)) => v <= wrap(hi),
        (Some(lo), Some(hi)) => {
            let (lo, hi) = (wrap(lo), wrap(hi));
            if lo <= hi { v >= lo && v <= hi } else { v >= lo || v <= hi }
        }
    }
}

fn matches(w: &W, ctx: &Ctx, e: Ent, a: &SelArgs, base: [f64; 3], default_player: bool) -> bool {
    let Some(p) = w.feet(e) else { return false };
    let ty = w.type_id(e);
    if a.types.is_empty() {
        if default_player && ty != "minecraft:player" {
            return false;
        }
    } else {
        for (t, n) in &a.types {
            if (ty == t) == *n {
                return false;
            }
        }
    }
    let d2: f64 = (0..3).map(|i| (p[i] - base[i]).powi(2)).sum();
    if a.r.is_some_and(|r| d2 > r * r) || a.rm.is_some_and(|r| d2 < r * r) {
        return false;
    }
    if a.dx.is_some() || a.dy.is_some() || a.dz.is_some() {
        let d = [a.dx.unwrap_or(0.0), a.dy.unwrap_or(0.0), a.dz.unwrap_or(0.0)];
        for i in 0..3 {
            let (lo, hi) = if d[i] >= 0.0 { (base[i], base[i] + d[i] + 1.0) } else { (base[i] + d[i], base[i] + 1.0) };
            if p[i] < lo.floor() || p[i] >= hi.floor().max(lo.floor() + 1.0) {
                return false;
            }
        }
    }
    if !a.names.is_empty() {
        let name = w.name(e);
        for (n, neg) in &a.names {
            if (name == *n) == *neg {
                return false;
            }
        }
    }
    if !a.tags.is_empty() {
        let tags = w.tags(e);
        for (t, neg) in &a.tags {
            // tag= （空）は「タグが 1 つも無い」
            let has = if t.is_empty() { tags.is_empty() } else { tags.iter().any(|x| x == t) };
            if has == *neg {
                return false;
            }
        }
    }
    for (f, neg) in &a.families {
        let has = match e {
            Ent::Mob(r) => w.ents.mobs.list.get(&r).is_some_and(|m| m.def().families.iter().any(|x| x == f)),
            _ => {
                let fam: &[&str] = if ty == "minecraft:player" { &["player", "mob"] } else { &["item", "inanimate"] };
                fam.contains(&f.as_str())
            }
        };
        if has == *neg {
            return false;
        }
    }
    let player = match e {
        Ent::Player(id) => w.sessions.get(&id),
        _ => None,
    };
    if !a.m.is_empty() {
        let Some(s) = player else { return false };
        for (m, neg) in &a.m {
            let m = if *m == 5 { w.shared.config.gamemode } else { *m };
            if (s.game_mode == m) == *neg {
                return false;
            }
        }
    }
    if a.l.is_some() || a.lm.is_some() {
        let Some(s) = player else { return false };
        let lv = s.body.level().0;
        if a.l.is_some_and(|l| lv > l) || a.lm.is_some_and(|l| lv < l) {
            return false;
        }
    }
    if a.rx.is_some() || a.rxm.is_some() || a.ry.is_some() || a.rym.is_some() {
        let [yaw, pitch] = w.rot(e);
        if !rot_in(pitch, a.rxm, a.rx) || !rot_in(yaw, a.rym, a.ry) {
            return false;
        }
    }
    if !a.scores.is_empty() {
        let key = w.score_key(e);
        let sb = w.shared.ws.scoreboard.lock().unwrap();
        for (obj, r, neg) in &a.scores {
            let v = sb.objective(obj).and_then(|o| o.scores.get(&key)).copied();
            let ok = v.is_some_and(|v| in_range(v, *r));
            if ok == *neg {
                return false;
            }
        }
    }
    if !a.hasitem.is_empty() {
        let Some(s) = player else { return false };
        for h in &a.hasitem {
            if !has_item(w, s, h) {
                return false;
            }
        }
    }
    let _ = ctx;
    true
}

fn has_item(w: &W, s: &super::session::Session, h: &HasItem) -> bool {
    let t = &w.shared.tables;
    let Some(info) = t.by_name(&h.item) else { return false };
    let id = info.id;
    let slots: Vec<(i32, &Option<super::items::Stack>)> = match h.location.as_deref() {
        None => s.inv.main.iter().chain(s.inv.armor.iter()).chain(s.inv.offhand.iter()).enumerate().map(|(i, x)| (i as i32, x)).collect(),
        Some("slot.weapon.mainhand") => vec![(0, &s.inv.main[s.inv.held_slot as usize])],
        Some("slot.weapon.offhand") => vec![(0, &s.inv.offhand[0])],
        Some("slot.hotbar") => s.inv.main[..9].iter().enumerate().map(|(i, x)| (i as i32, x)).collect(),
        Some("slot.inventory") => s.inv.main[9..].iter().enumerate().map(|(i, x)| (i as i32, x)).collect(),
        Some("slot.armor.head") => vec![(0, &s.inv.armor[0])],
        Some("slot.armor.chest") => vec![(0, &s.inv.armor[1])],
        Some("slot.armor.legs") => vec![(0, &s.inv.armor[2])],
        Some("slot.armor.feet") => vec![(0, &s.inv.armor[3])],
        Some(_) => return false,
    };
    let mut total = 0i32;
    for (i, st) in slots {
        if h.slot.is_some_and(|r| !in_range(i, r)) {
            continue;
        }
        if let Some(st) = st {
            if st.id == id && h.data.is_none_or(|d| d == st.meta) {
                total += st.count as i32;
            }
        }
    }
    match h.quantity {
        None => total > 0,
        Some((r, neg)) => in_range(total, r) != neg,
    }
}

/// プレイヤー・落ちている物・生きているモブ。
fn all_ents(w: &W) -> Vec<Ent> {
    let mut v: Vec<Ent> = w.players().into_iter().map(Ent::Player).collect();
    v.extend(w.ents.items.keys().map(|&k| Ent::Item(k)));
    v.extend(w.ents.mobs.list.values().filter(|m| m.dead.is_none()).map(|m| Ent::Mob(m.rid)));
    v.extend(w.ents.mobs.proj_ids().into_iter().map(Ent::Proj));
    v
}

/// セレクタに合うエンティティ（近い順など BDS の並び）。
pub fn select(w: &mut W, ctx: &Ctx, t: &Target) -> Vec<Ent> {
    match t {
        Target::Name(n) => w
            .players()
            .into_iter()
            .filter(|id| w.sessions[id].identity.display_name.eq_ignore_ascii_case(n))
            .map(Ent::Player)
            .collect(),
        Target::Sel(kind, a) => {
            let base = [
                a.x.map(|(v, rel)| if rel { ctx.pos[0] + v } else { v }).unwrap_or(ctx.pos[0]),
                a.y.map(|(v, rel)| if rel { ctx.pos[1] + v } else { v }).unwrap_or(ctx.pos[1]),
                a.z.map(|(v, rel)| if rel { ctx.pos[2] + v } else { v }).unwrap_or(ctx.pos[2]),
            ];
            let default_player = matches!(kind, 'a' | 'p' | 'r');
            let cands: Vec<Ent> = match kind {
                's' => ctx.executor.into_iter().collect(),
                'e' => all_ents(w),
                'r' if a.types.iter().any(|(t, n)| !n && t != "minecraft:player") => all_ents(w),
                _ => w.players().into_iter().map(Ent::Player).collect(),
            };
            let alive_only = matches!(kind, 'p' | 'r');
            // 次元: @e @p @r と、位置の引数（x y z r rm dx dy dz）付きは実行者の次元（ctx.dim）だけ。位置の無い @a は全部の次元（12/7）
            let positional = a.x.is_some() || a.y.is_some() || a.z.is_some() || a.r.is_some() || a.rm.is_some() || a.dx.is_some() || a.dy.is_some() || a.dz.is_some();
            let same_dim = *kind != 's' && (*kind != 'a' || positional);
            let mut hit: Vec<(f64, Ent)> = cands
                .into_iter()
                .filter(|&e| !same_dim || w.dim_of(e) == ctx.dim)
                .filter(|&e| (!alive_only || w.alive(e)) && matches(w, ctx, e, a, base, default_player && *kind != 's'))
                .map(|e| {
                    let p = w.feet(e).unwrap_or(base);
                    ((0..3).map(|i| (p[i] - base[i]).powi(2)).sum::<f64>(), e)
                })
                .collect();
            match kind {
                'r' => {
                    // 混ぜる
                    for i in (1..hit.len()).rev() {
                        let j = (w.rng.next() % (i as u64 + 1)) as usize;
                        hit.swap(i, j);
                    }
                    let c = a.c.unwrap_or(1).unsigned_abs() as usize;
                    hit.truncate(c);
                }
                _ => {
                    hit.sort_by(|x, y| x.0.total_cmp(&y.0));
                    let c = a.c.or(if *kind == 'p' { Some(1) } else { None });
                    if let Some(c) = c {
                        if c < 0 {
                            hit.reverse();
                        }
                        hit.truncate(c.unsigned_abs() as usize);
                    }
                }
            }
            hit.into_iter().map(|x| x.1).collect()
        }
    }
}

impl Target {
    /// プレイヤーしか選ばないか（@a @p・名前・type=player）。
    pub fn is_name(&self) -> Option<&str> {
        match self {
            Target::Name(n) => Some(n),
            _ => None,
        }
    }
}
