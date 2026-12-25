//! セレクタ（@s @a @p @r @e と名前）。引数: x y z r rm dx dy dz name type c m l lm tag family rx rxm ry rym scores hasitem。
//! 探すのは入っているプレイヤーと、落ちている物（Entities.items）と、モブ（Entities.mobs）だけ。ワールドのブロックは見ない。

use super::cmd_parse::{in_range, range_i, split_coords, unquote, CoordKind};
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
    /// haspermission（名前・enabled か）
    pub permissions: Vec<(&'static str, bool)>,
    /// has_property（名前・比べ方・! か）
    pub properties: Vec<(String, PropWant, bool)>,
}

#[derive(Clone, Debug)]
pub enum Target {
    /// @s @a @p @r @e @n @initiator（'i'）と引数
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

fn gm_of(s: &str) -> Option<i32> {
    Some(match s.to_ascii_lowercase().as_str() {
        "0" | "s" | "survival" => 0,
        "1" | "c" | "creative" => 1,
        "2" | "a" | "adventure" => 2,
        "spectator" => 6,
        "d" | "default" => 5,
        _ => return None,
    })
}

/// 読めなかったわけ。Syntax は渡した文字の中の、読めなかった語の始まりと終わり（BDS と同じ所を指す）
pub enum ScanErr {
    Syntax(usize, usize),
    Meaning(&'static str, Vec<String>),
}

/// inputpermission の名前（haspermission で使う）
pub const PERMISSIONS: [&str; 11] = ["camera", "movement", "lateral_movement", "sneak", "jump", "mount", "dismount", "move_forward", "move_backward", "move_left", "move_right"];
const HASITEM_PLACES: [&str; 14] = [
    "slot.weapon.mainhand", "slot.weapon.offhand", "slot.armor.head", "slot.armor.chest", "slot.armor.legs", "slot.armor.feet", "slot.armor.body", "slot.hotbar", "slot.inventory",
    "slot.enderchest", "slot.saddle", "slot.armor", "slot.chest", "slot.equippable",
];

/// セレクタの [ ] の中を前から読む
struct Rd<'a> {
    s: &'a str,
    i: usize,
    /// 中身の誤り（初めの 1 つ）。形は最後まで読む
    mean: Option<(&'static str, Vec<String>)>,
}

impl<'a> Rd<'a> {
    fn ws(&mut self) {
        self.i = super::cmd_syntax::skip_ws(self.s.as_bytes(), self.i);
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.as_bytes().get(self.i).copied()
    }
    fn wrong(&mut self, k: &'static str, p: Vec<String>) {
        self.mean.get_or_insert((k, p));
    }
    /// 今の語を指す誤り
    fn bad<T>(&mut self) -> Result<T, ScanErr> {
        self.ws();
        Err(ScanErr::Syntax(self.i, super::cmd_syntax::lexeme(self.s, self.i)))
    }
    fn eat(&mut self, c: u8) -> bool {
        let y = self.peek() == Some(c);
        self.i += y as usize;
        y
    }
    fn need(&mut self, c: u8) -> Result<(), ScanErr> {
        if self.eat(c) { Ok(()) } else { self.bad() }
    }
    /// 記号でない 1 語か引用符の中身。無ければ None（位置は動かさない）
    fn word(&mut self) -> Option<String> {
        match self.peek()? {
            b'"' => {
                let (t, e) = super::cmd_syntax::quoted(self.s, self.i)?;
                self.i = e;
                Some(t)
            }
            b'[' | b']' | b'{' | b'}' | b'=' | b',' | b'!' => None,
            _ => {
                let e = super::cmd_syntax::lexeme(self.s, self.i);
                let t = self.s[self.i..e].to_string();
                self.i = e;
                Some(t)
            }
        }
    }
    /// 1 語を読んで f で確かめる。合わなければその語を指す誤り
    fn via<T>(&mut self, f: impl Fn(&str) -> Option<T>) -> Result<T, ScanErr> {
        self.ws();
        let at = self.i;
        if let Some(v) = self.word().and_then(|w| f(&w)) {
            return Ok(v);
        }
        self.i = at;
        self.bad()
    }
    fn int(&mut self) -> Result<i32, ScanErr> {
        self.via(|w| w.parse().ok())
    }
    /// 範囲（! 付きも）
    fn range(&mut self) -> Result<((Option<i32>, Option<i32>), bool), ScanErr> {
        let n = self.eat(b'!');
        Ok((self.via(range_i)?, n))
    }
}

fn read_hasitem(r: &mut Rd, out: &mut Vec<HasItem>) -> Result<(), ScanErr> {
    r.need(b'{')?;
    let mut h = HasItem { item: String::new(), data: None, quantity: None, location: None, slot: None };
    loop {
        let k = r.via(|w| matches!(w, "item" | "data" | "quantity" | "location" | "slot").then(|| w.to_string()))?;
        r.need(b'=')?;
        match k.as_str() {
            "item" => {
                h.item = r.via(|w| {
                    let n = if w.contains(':') { w.to_ascii_lowercase() } else { format!("minecraft:{}", w.to_ascii_lowercase()) };
                    known_item(&n).then_some(n)
                })?
            }
            "data" => h.data = r.int()?.try_into().ok(),
            "quantity" => h.quantity = Some(r.range()?),
            "location" => h.location = Some(r.via(|w| HASITEM_PLACES.contains(&w).then(|| w.to_string()))?),
            _ => h.slot = Some(r.range()?.0),
        }
        if !r.eat(b',') {
            break;
        }
    }
    r.need(b'}')?;
    if h.item.is_empty() {
        r.wrong("commands.hasitem.fail.noItem", vec![]);
    }
    if h.slot.is_some() && h.location.is_none() {
        r.wrong("commands.hasitem.fail.slotNoLocation", vec![]);
    }
    out.push(h);
    Ok(())
}

/// has_property の 1 つ
#[derive(Clone, Debug, PartialEq)]
pub enum PropWant {
    /// 持っているか（property=名前）
    Has,
    Text(String),
    Bool(bool),
    Range(f64, f64),
}

fn read_property(r: &mut Rd) -> Result<(String, PropWant, bool), ScanErr> {
    let k = r.via(|w| (w == "property" || known_property(w)).then(|| w.to_string()))?;
    r.need(b'=')?;
    let n = r.eat(b'!');
    if k == "property" {
        return Ok((r.via(|w| known_property(w).then(|| w.to_string()))?, PropWant::Has, n));
    }
    // 文字の値は引用符が要る（{minecraft:climate_variant=temperate} は構文の誤り）
    let q = r.peek() == Some(b'"');
    let v = r.via(|w| {
        if q {
            return Some(PropWant::Text(w.to_string()));
        }
        match w {
            "true" => return Some(PropWant::Bool(true)),
            "false" => return Some(PropWant::Bool(false)),
            _ => {}
        }
        let f = |x: &str, d: f64| if x.is_empty() { Some(d) } else { x.parse::<f64>().ok() };
        match w.split_once("..") {
            Some((a, b)) if !(a.is_empty() && b.is_empty()) => Some(PropWant::Range(f(a, f64::MIN)?, f(b, f64::MAX)?)),
            Some(_) => None,
            None => w.parse::<f64>().ok().map(|v| PropWant::Range(v, v)),
        }
    })?;
    Ok((k, v, n))
}

/// s の at から始まるセレクタ（@e[…]・名前）を読む。返すのは結果と、読み終わった位置。
/// 誤りの指す所・同じ引数の重なり・角度の範囲などは BDS 1.26.70.3 で撮った（12/22）
pub fn scan(s: &str, at: usize) -> (Result<Target, ScanErr>, usize) {
    let mut r = Rd { s, i: at, mean: None };
    let v = scan_in(&mut r);
    (v, r.i)
}

fn scan_in(r: &mut Rd) -> Result<Target, ScanErr> {
    if r.peek() != Some(b'@') {
        return match r.word() {
            Some(w) if !w.is_empty() => Ok(Target::Name(w)),
            _ => r.bad(),
        };
    }
    let kind = r.via(|w| {
        Some(match w.to_ascii_lowercase().as_str() {
            "@s" => 's',
            "@a" => 'a',
            "@p" => 'p',
            "@r" => 'r',
            "@e" => 'e',
            "@n" => 'n',
            "@initiator" => 'i',
            _ => return None,
        })
    })?;
    let mut a = SelArgs::default();
    let after = r.i;
    if !r.eat(b'[') {
        r.i = after;
        return Ok(Target::Sel(kind, a));
    }
    let mean = |k: &'static str| Err(ScanErr::Meaning(k, vec![]));
    let mut seen: Vec<String> = vec![];
    loop {
        r.ws();
        let k = r.via(|w| {
            let w = w.to_ascii_lowercase();
            matches!(
                w.as_str(),
                "x" | "y" | "z" | "r" | "rm" | "dx" | "dy" | "dz" | "name" | "type" | "tag" | "family" | "c" | "m" | "l" | "lm" | "rx" | "rxm" | "ry" | "rym" | "scores" | "hasitem" | "haspermission" | "has_property"
            )
            .then_some(w)
        })?;
        r.need(b'=')?;
        if !matches!(k.as_str(), "name" | "type" | "tag" | "family" | "m" | "hasitem" | "scores" | "haspermission" | "has_property") {
            if seen.contains(&k) {
                r.wrong("commands.generic.duplicateSelectorArgument", vec![k.clone()]);
            }
            seen.push(k.clone());
        }
        let coord = |w: &str| match split_coords(w).as_deref() {
            Some([c]) if c.kind != CoordKind::Local => Some((c.v, c.kind == CoordKind::Rel)),
            _ => None,
        };
        let num = |w: &str| w.parse::<f64>().ok().filter(|v| v.is_finite());
        match k.as_str() {
            "x" => a.x = Some(r.via(coord)?),
            "y" => a.y = Some(r.via(coord)?),
            "z" => a.z = Some(r.via(coord)?),
            "r" => a.r = Some(r.via(num)?),
            "rm" => a.rm = Some(r.via(num)?),
            "dx" => a.dx = Some(r.via(num)?),
            "dy" => a.dy = Some(r.via(num)?),
            "dz" => a.dz = Some(r.via(num)?),
            "name" => {
                let n = r.eat(b'!');
                let v = r.via(|w| Some(w.to_string()))?;
                a.names.push((v, n));
            }
            "type" => {
                let n = r.eat(b'!');
                let mut t = r.via(|w| {
                    let w = w.to_ascii_lowercase();
                    let t = if w.contains(':') { w } else { format!("minecraft:{w}") };
                    known_entity_type(&t).then_some(t)
                })?;
                // BDS と同じ別名（村人は villager_v2 として動いている）
                if t == "minecraft:villager" || t == "minecraft:zombie_villager" {
                    t.push_str("_v2");
                }
                a.types.push((t, n));
            }
            "tag" | "family" => {
                let n = r.eat(b'!');
                // tag=（空）は「タグが 1 つも無い」
                let v = r.word().unwrap_or_default();
                if k == "tag" { a.tags.push((v, n)) } else { a.families.push((v, n)) }
            }
            "c" => {
                a.c = Some(r.int()?);
                if a.c == Some(0) {
                    r.wrong("Entity count cannot be 0", vec![]);
                }
            }
            "m" => {
                let n = r.eat(b'!');
                let g = r.via(|w| gm_of(w).map(Ok).or_else(|| w.parse::<i32>().ok().map(|_| Err(w.to_string()))))?;
                match g {
                    Ok(g) => a.m.push((g, n)),
                    Err(w) => r.wrong("commands.gamemode.fail.invalid", vec![w]),
                }
            }
            "l" => a.l = Some(r.via(|w| w.parse().ok().filter(|v| *v >= 0))?),
            "lm" => a.lm = Some(r.via(|w| w.parse().ok().filter(|v| *v >= 0))?),
            "rx" => a.rx = Some(r.via(num)? as f32),
            "rxm" => a.rxm = Some(r.via(num)? as f32),
            "ry" => a.ry = Some(r.via(num)? as f32),
            "rym" => a.rym = Some(r.via(num)? as f32),
            "scores" => {
                r.need(b'{')?;
                loop {
                    let o = r.via(|w| Some(w.to_string()))?;
                    r.need(b'=')?;
                    let (v, n) = r.range()?;
                    a.scores.push((o, v, n));
                    if !r.eat(b',') {
                        break;
                    }
                }
                r.need(b'}')?;
            }
            "hasitem" => {
                if r.eat(b'[') {
                    loop {
                        if r.peek() != Some(b'{') {
                            return r.bad();
                        }
                        read_hasitem(r, &mut a.hasitem)?;
                        if !r.eat(b',') {
                            break;
                        }
                    }
                    r.need(b']')?;
                } else {
                    read_hasitem(r, &mut a.hasitem)?;
                }
            }
            "haspermission" => {
                r.need(b'{')?;
                loop {
                    let p = r.via(|w| PERMISSIONS.iter().find(|x| **x == w).copied())?;
                    r.need(b'=')?;
                    let on = r.via(|w| match w {
                        "enabled" => Some(true),
                        "disabled" => Some(false),
                        _ => None,
                    })?;
                    a.permissions.push((p, on));
                    if !r.eat(b',') {
                        break;
                    }
                }
                r.need(b'}')?;
            }
            _ => {
                r.need(b'{')?;
                loop {
                    let p = read_property(r)?;
                    a.properties.push(p);
                    if !r.eat(b',') {
                        break;
                    }
                }
                r.need(b'}')?;
            }
        }
        if !r.eat(b',') {
            break;
        }
    }
    r.need(b']')?;
    // 中身の誤り（BDS の文のまま）
    if let Some((k, p)) = r.mean.take() {
        return Err(ScanErr::Meaning(k, p));
    }
    if a.types.iter().filter(|t| !t.1).count() > 1 {
        return mean("commands.generic.duplicateType");
    }
    if a.names.iter().filter(|t| !t.1).count() > 1 {
        return mean("commands.generic.tooManyNames");
    }
    if matches!(kind, 'p' | 'a') && a.types.iter().any(|(t, n)| !n && t != "minecraft:player") {
        return mean("commands.generic.invalidPlayerType");
    }
    if a.r.is_some_and(|v| v < 0.0) || a.rm.is_some_and(|v| v < 0.0) {
        return mean("commands.generic.radiusNegative");
    }
    if a.r.zip(a.rm).is_some_and(|(r, m)| m > r) {
        return mean("commands.generic.radiusError");
    }
    let out = |v: Option<f32>, l: f32| v.is_some_and(|v| !(-l..=l).contains(&v));
    if out(a.rx, 90.0) || out(a.rxm, 90.0) || out(a.ry, 180.0) || out(a.rym, 180.0) {
        return mean("commands.generic.rotationError");
    }
    Ok(Target::Sel(kind, a))
}

/// "@a[r=5]" や名前を読む。構文の誤りは [前, その語, 後]（この文字の中。行全体の位置には commands::selector_err が直す）
pub fn parse(s: &str) -> Result<Target, SelErr> {
    let s = s.trim();
    if s.is_empty() {
        return Err(("commands.generic.player.notFound", vec![]));
    }
    if !s.starts_with('@') {
        return Ok(Target::Name(unquote(s)));
    }
    match scan(s, 0) {
        (Ok(t), _) => Ok(t),
        (Err(ScanErr::Syntax(a, b)), _) => Err(("commands.generic.syntax", vec![s[..a].to_string(), s[a..b].to_string(), s[b..].to_string()])),
        (Err(ScanErr::Meaning(k, p)), _) => Err((k, p)),
    }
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

/// 角度が lo..=hi か。範囲は回り込まない（ry=180,rym=179 に向き 180 の人は合わない。向きは -180 以上 180 未満。BDS 12/22）
fn rot_in(v: f32, lo: Option<f32>, hi: Option<f32>) -> bool {
    let v = wrap(v);
    lo.is_none_or(|lo| v >= lo) && hi.is_none_or(|hi| v <= hi)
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
    // ちょうどの距離は入る（位置は f32 で持つので、端はわずかに広げる）
    if a.r.is_some_and(|r| d2 > r * r + 1e-3) || a.rm.is_some_and(|r| d2 < r * r - 1e-3) {
        return false;
    }
    if a.dx.is_some() || a.dy.is_some() || a.dz.is_some() {
        // BDS: 体の箱が、基準から d + 1 ブロックの箱に重なれば入る（足もとの点ではない。
        // y=101,dy=0 に足もと 100 の防具立てが入り、y=102 では入らない。dx=5 に 6 先の防具立てが入る。12/22）
        let d = [a.dx.unwrap_or(0.0), a.dy.unwrap_or(0.0), a.dz.unwrap_or(0.0)];
        let (bw, bh) = w.body_size(e);
        for i in 0..3 {
            let (lo, hi) = if d[i] >= 0.0 { (base[i], base[i] + d[i] + 1.0) } else { (base[i] + d[i], base[i] + 1.0) };
            let (el, eh) = if i == 1 { (p[1], p[1] + bh) } else { (p[i] - bw / 2.0, p[i] + bw / 2.0) };
            if eh <= lo || el >= hi {
                return false;
            }
        }
    }
    if !a.names.is_empty() {
        let name = w.name(e);
        for (n, neg) in &a.names {
            // 大文字・小文字は区別しない（name=s3 に S3 が合う。12/22 BDS）
            if (name == *n || name.to_lowercase() == n.to_lowercase()) == *neg {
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
            Ent::Mob(r) => w.ents.mobs.list.get(&r).is_some_and(|m| m.has_family(f)),
            // オーブだけ inanimate（BDS 1.26.70.3 12/23・bp/OpVa）
            Ent::Proj(_) if ty == super::xp::ORB_ID => f == "inanimate",
            _ => {
                // 人は player だけ・落ちている物はどれにも入らない（12/22 BDS: family=mob に人は入らず、inanimate に物は入らない）
                let fam: &[&str] = if ty == "minecraft:player" { &["player"] } else { &[] };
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
            // 点が無い相手は、! を付けても合わない（12/22 BDS）
            if !v.is_some_and(|v| in_range(v, *r) != *neg) {
                return false;
            }
        }
    }
    for h in &a.hasitem {
        let ok = match player {
            Some(s) => has_item(w, s, h),
            // モブは手と防具を見る（12/22 BDS: りんごを持たせた防具立てが hasitem={item=apple,location=slot.weapon.mainhand} に合う）
            None => mob_has_item(w, e, h),
        };
        if !ok {
            return false;
        }
    }
    for (p, on) in &a.permissions {
        let Some(s) = player else { return false };
        if super::cmd_more::input_allowed(s.input_locks, p) != *on {
            return false;
        }
    }
    for (n, want, neg) in &a.properties {
        if property_is(w, e, n, want) == *neg {
            return false;
        }
    }
    let _ = ctx;
    true
}

/// 数の欄の結果。どこにも無ければ 0 個
fn count_fits(total: i32, h: &HasItem) -> bool {
    match h.quantity {
        None => total > 0,
        Some((r, neg)) => in_range(total, r) != neg,
    }
}

fn mob_has_item(w: &W, e: Ent, h: &HasItem) -> bool {
    let Ent::Mob(r) = e else { return false };
    let (Some(m), Some(info)) = (w.ents.mobs.list.get(&r), w.shared.tables.by_name(&h.item)) else { return false };
    let id = info.id;
    let armor = |i: usize| m.stand.as_ref().map_or_else(|| m.slot(i), |s| s.armor[i].as_ref());
    let all = [
        ("slot.weapon.mainhand", m.equipment.as_ref()),
        ("slot.weapon.offhand", m.stand.as_ref().map_or_else(|| m.gear.as_ref().and_then(|g| g.off.as_ref()), |s| s.offhand.as_ref())),
        ("slot.armor.head", armor(0)),
        ("slot.armor.chest", armor(1)),
        ("slot.armor.legs", armor(2)),
        ("slot.armor.feet", armor(3)),
    ];
    let mut total = 0;
    for (place, st) in all {
        if h.location.as_deref().is_some_and(|l| l != place) || h.slot.is_some_and(|r| !in_range(0, r)) {
            continue;
        }
        if let Some(st) = st {
            if st.id == id && h.data.is_none_or(|d| d == st.meta) {
                total += st.count as i32;
            }
        }
    }
    count_fits(total, h)
}

/// has_property の 1 つが合うか（property=名前 は、持っているか）
fn property_is(w: &W, e: Ent, name: &str, want: &PropWant) -> bool {
    let Some(v) = crate::script::host::query::prop_of(w, e, name) else { return false };
    match want {
        PropWant::Has => true,
        PropWant::Text(t) => v.as_str() == Some(t),
        PropWant::Bool(b) => v.as_bool() == Some(*b),
        PropWant::Range(a, b) => v.as_f64().is_some_and(|v| v >= *a - 1e-6 && v <= *b + 1e-6),
    }
}

static ITEMS: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
/// アイテムの名前の一覧を覚える（起動時に 1 回。hasitem の知らない名前を構文の誤りにする）
pub fn set_items<'a>(names: impl Iterator<Item = &'a str>) {
    let _ = ITEMS.set(names.map(|n| n.to_ascii_lowercase()).collect());
}
fn known_item(n: &str) -> bool {
    use std::sync::OnceLock;
    static BDS: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
    let Some(all) = ITEMS.get() else { return true };
    all.contains(n)
        || BDS
            .get_or_init(|| super::command_tree::tree().enum_values("Item").into_iter().map(|v| if v.contains(':') { v.to_string() } else { format!("minecraft:{v}") }).collect())
            .contains(n)
}

/// エンティティのプロパティの名前か（BDS の列挙と、パックの実体のもの）
fn known_property(n: &str) -> bool {
    use std::sync::OnceLock;
    static ALL: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: std::collections::HashSet<String> = super::command_tree::tree().enum_values("EntityPropertySelector").into_iter().filter(|x| x.contains(':')).map(String::from).collect();
        v.extend((0..).map_while(super::mobs::custom::entity).flat_map(|d| d.props.iter().map(|p| p.name.clone())));
        v
    })
    .contains(n)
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
    count_fits(total, h)
}

/// プレイヤー・落ちている物・生きているモブ。
fn all_ents(w: &W, a: &SelArgs) -> Vec<Ent> {
    let mut v: Vec<Ent> = w.players().into_iter().map(Ent::Player).collect();
    v.extend(w.ents.items.keys().map(|&k| Ent::Item(k)));
    v.extend(w.ents.mobs.list.values().filter(|m| m.dead.is_none() && m.health > 0.0).map(|m| Ent::Mob(m.rid)));
    v.extend(w.ents.mobs.proj_ids().into_iter().map(Ent::Proj));
    // 経験値オーブは何百個にもなるので、種類・家族・タグでどうせ合わないときは並べない
    if a.types.iter().all(|(t, neg)| *neg || t == super::xp::ORB_ID)
        && a.families.iter().all(|(f, neg)| *neg || f == "inanimate")
        && (w.ents.orbs.list.any_tagged() || a.tags.iter().all(|(t, neg)| *neg || t.is_empty()))
    {
        v.extend(w.ents.orbs.list.keys().map(|&r| Ent::Proj(r)));
    }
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
                // @initiator は NPC の会話を始めた人。会話の外では誰にも合わない（12/22 BDS: noTargetMatch）
                'i' => vec![],
                's' => ctx.executor.into_iter().collect(),
                'e' | 'n' => all_ents(w, a),
                'r' if a.types.iter().any(|(t, n)| !n && t != "minecraft:player") => all_ents(w, a),
                _ => w.players().into_iter().map(Ent::Player).collect(),
            };
            let alive_only = matches!(kind, 'p' | 'r' | 'n');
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
                    // 同じ距離なら、モブを出た順に・人は最後（12/22 BDS）
                    hit.sort_by_key(|x| (matches!(x.1, Ent::Player(_)), match x.1 { Ent::Player(i) => i, Ent::Item(r) | Ent::Mob(r) | Ent::Proj(r) => r }));
                    hit.sort_by(|x, y| x.0.total_cmp(&y.0));
                    let c = a.c.or(if matches!(kind, 'p' | 'n') { Some(1) } else { None });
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
