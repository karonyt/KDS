//! Molang（サーバー側で評価するもの）。起動時に文字列を木（Expr）にし、毎 tick は木をたどるだけ。
//!
//! - 字句: 数・'文字列'・名前（q./query./v./variable./t./temp./c./context./math.）・演算子。大文字小文字は区別しない（文字列の中は区別する）。
//! - 文: `;` で区切ると「複雑な式」（return の値、無ければ 0）。区切らなければ式の値（BDS と同じ）。
//! - 演算: + - * / ! && || < <= > >= == != ?: ?(else なし) ?? = {} loop break continue return。
//! - math.*: abs・sin/cos（度）・asin/acos/atan/atan2（度）・ceil・floor・round・trunc・clamp・exp・ln・lerp・lerprotate・
//!   inverse_lerp・max・min・min_angle・mod・pi・pow・random・random_integer・die_roll・die_roll_integer・sqrt・hermite_blend・sign・copy_sign。
//! - query は名前を Q（番号）に直しておき、評価は Env::query（モブなどが答える）。知らない query は 0（読み込みのとき 1 度だけ出す）。
//! - 定数だけの式は読み込みのときに計算しておく（Expr::N）。

use std::collections::HashMap;
use std::sync::RwLock;

/// 文字列を番号にしたもの（文字列の比べ・変数の名前）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Sym(pub u32);

struct Interner {
    map: HashMap<&'static str, u32>,
    list: Vec<&'static str>,
}

static INTERN: RwLock<Option<Interner>> = RwLock::new(None);

/// 文字列 → 番号（同じ文字列は同じ番号。止めるまで持つ）
pub fn sym(s: &str) -> Sym {
    if let Some(i) = INTERN.read().unwrap().as_ref().and_then(|t| t.map.get(s).copied()) {
        return Sym(i);
    }
    let mut g = INTERN.write().unwrap();
    let t = g.get_or_insert_with(|| Interner { map: HashMap::new(), list: vec![""] });
    if let Some(&i) = t.map.get(s) {
        return Sym(i);
    }
    let st: &'static str = Box::leak(s.to_string().into_boxed_str());
    let i = t.list.len() as u32;
    t.list.push(st);
    t.map.insert(st, i);
    Sym(i)
}

/// 番号 → 文字列
pub fn sym_str(s: Sym) -> &'static str {
    INTERN.read().unwrap().as_ref().and_then(|t| t.list.get(s.0 as usize).copied()).unwrap_or("")
}

/// 値（数か文字列）
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum V {
    N(f32),
    S(Sym),
}

impl V {
    pub fn n(self) -> f32 {
        match self {
            V::N(x) => x,
            V::S(_) => 0.0,
        }
    }
    pub fn b(self) -> bool {
        match self {
            V::N(x) => x != 0.0,
            V::S(s) => s.0 != 0,
        }
    }
}

impl From<f32> for V {
    fn from(x: f32) -> V {
        V::N(x)
    }
}
impl From<bool> for V {
    fn from(x: bool) -> V {
        V::N(x as i32 as f32)
    }
}

/// 変数の置き場（v. は持ち主ごと・t. は 1 回の評価の間・c. は呼び出し側が渡すもの）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Var,
    Temp,
    Ctx,
}

/// サーバーで答える query（名前は小文字・query. は q. に直して引く）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Q {
    Property,
    HasProperty,
    IsBaby,
    IsAdult,
    Variant,
    MarkVariant,
    SkinId,
    Color,
    Color2,
    Health,
    MaxHealth,
    IsOnGround,
    IsInWater,
    IsInWaterOrRain,
    IsInLava,
    IsOnFire,
    IsAlive,
    HasTarget,
    IsAngry,
    IsTamed,
    IsSaddled,
    IsSitting,
    IsSheared,
    IsCharged,
    IsPowered,
    IsChested,
    IsMoving,
    IsRiding,
    HasRider,
    RiderCount,
    IsLeashed,
    LifeTime,
    TimeOfDay,
    Day,
    MoonPhase,
    LastHitByPlayer,
    Position,
    PositionDelta,
    BodyYRotation,
    BodyXRotation,
    HeadYRotation,
    TargetXRotation,
    TargetYRotation,
    GroundSpeed,
    VerticalSpeed,
    Scoreboard,
    HasOwner,
    IsNameAny,
    IsItemNameAny,
    EquippedItemAnyTag,
    EquippedItemAllTag,
    GetEquippedItemName,
    IsUsingItem,
    IsSneaking,
    IsSprinting,
    IsSwimming,
    IsJumping,
    IsGliding,
    IsSleeping,
    OutOfControl,
    IsDelayedAttacking,
    IsCasting,
    IsRoaring,
    IsAvoidingMobs,
    IsEating,
    IsGrazing,
    IsIllagerCaptain,
    IsBreathing,
    IsLevitating,
    HasBiomeTag,
    IsSnowCovered,
    IsInContactWithWater,
    BlockProperty,
    BlockState,
    HasBlockProperty,
    HasBlockState,
    BlockNeighborHasAnyTag,
    BlockHasAnyTag,
    AboveTopSolid,
    Heightmap,
    IsInUi,
    ActorCount,
    ServerMemoryTier,
    Difficulty,
    IsNight,
    IsDay,
    Weather,
    CardinalFacing2d,
    ModifiedDistanceMoved,
    Scale,
    IsEnchanted,
    Distance,
    AllAnimationsFinished,
    AnyAnimationFinished,
    AnimTime,
    IsAttached,
    IsStackable,
    InventorySlotCount,
    CountItem,
    EquipmentCount,
    HasAnyFamily,
    HeadIsInWater,
    AllTags,
    AnyTag,
    AngerLevel,
    HadComponentGroup,
    PlayerLevel,
    /// query.noise(x, z): 2 次元のノイズ（推測: Java の BIOME_INFO_NOISE と同じ、種 2345 の Simplex。地形の花の量に使う）
    Noise,
    Unknown,
}

fn q_of(name: &str) -> Q {
    use Q::*;
    match name {
        "property" => Property,
        "noise" => Noise,
        "has_property" => HasProperty,
        "is_baby" => IsBaby,
        "is_adult" => IsAdult,
        "variant" => Variant,
        "mark_variant" => MarkVariant,
        "skin_id" => SkinId,
        "color" => Color,
        "color2" => Color2,
        "health" => Health,
        "max_health" => MaxHealth,
        "is_on_ground" => IsOnGround,
        "is_in_water" => IsInWater,
        "is_in_water_or_rain" => IsInWaterOrRain,
        "is_in_lava" => IsInLava,
        "is_on_fire" => IsOnFire,
        "is_alive" => IsAlive,
        "has_target" => HasTarget,
        "is_angry" => IsAngry,
        "is_tamed" => IsTamed,
        "is_saddled" => IsSaddled,
        "is_sitting" => IsSitting,
        "is_sheared" => IsSheared,
        "is_charged" => IsCharged,
        "is_powered" => IsPowered,
        "is_chested" => IsChested,
        "is_moving" => IsMoving,
        "is_riding" => IsRiding,
        "has_rider" => HasRider,
        "rider_count" => RiderCount,
        "is_leashed" => IsLeashed,
        "life_time" => LifeTime,
        "time_of_day" => TimeOfDay,
        "day" => Day,
        "moon_phase" => MoonPhase,
        "last_hit_by_player" => LastHitByPlayer,
        "position" => Position,
        "position_delta" => PositionDelta,
        "body_y_rotation" => BodyYRotation,
        "body_x_rotation" => BodyXRotation,
        "head_y_rotation" => HeadYRotation,
        "target_x_rotation" => TargetXRotation,
        "target_y_rotation" => TargetYRotation,
        "ground_speed" => GroundSpeed,
        "vertical_speed" => VerticalSpeed,
        "scoreboard" => Scoreboard,
        "has_owner" => HasOwner,
        "is_name_any" => IsNameAny,
        "is_item_name_any" => IsItemNameAny,
        "equipped_item_any_tag" => EquippedItemAnyTag,
        "equipped_item_all_tags" => EquippedItemAllTag,
        "get_equipped_item_name" => GetEquippedItemName,
        "is_using_item" => IsUsingItem,
        "is_sneaking" => IsSneaking,
        "is_sprinting" => IsSprinting,
        "is_swimming" => IsSwimming,
        "is_jumping" => IsJumping,
        "is_gliding" => IsGliding,
        "is_sleeping" => IsSleeping,
        "out_of_control" => OutOfControl,
        "is_delayed_attacking" => IsDelayedAttacking,
        "is_casting" => IsCasting,
        "is_roaring" => IsRoaring,
        "is_avoiding_mobs" => IsAvoidingMobs,
        "is_eating" => IsEating,
        "is_grazing" => IsGrazing,
        "is_illager_captain" => IsIllagerCaptain,
        "is_breathing" => IsBreathing,
        "is_levitating" => IsLevitating,
        "has_biome_tag" => HasBiomeTag,
        "is_snow_covered" => IsSnowCovered,
        "is_in_contact_with_water" => IsInContactWithWater,
        "block_property" => BlockProperty,
        "block_state" => BlockState,
        "has_block_property" => HasBlockProperty,
        "has_block_state" => HasBlockState,
        "block_neighbor_has_any_tag" => BlockNeighborHasAnyTag,
        "block_has_any_tag" | "relative_block_has_any_tag" => BlockHasAnyTag,
        "above_top_solid" => AboveTopSolid,
        "heightmap" => Heightmap,
        "is_in_ui" => IsInUi,
        "actor_count" => ActorCount,
        "server_memory_tier" => ServerMemoryTier,
        "difficulty" => Difficulty,
        "is_night" => IsNight,
        "is_day" => IsDay,
        "weather" => Weather,
        "cardinal_facing_2d" => CardinalFacing2d,
        "modified_distance_moved" => ModifiedDistanceMoved,
        "scale" => Scale,
        "is_enchanted" => IsEnchanted,
        "distance_from_camera" => Distance,
        "all_animations_finished" => AllAnimationsFinished,
        "any_animation_finished" => AnyAnimationFinished,
        "anim_time" => AnimTime,
        "is_attached" => IsAttached,
        "is_stackable" => IsStackable,
        "inventory_slot_count" => InventorySlotCount,
        "count_item" | "get_equipped_item_count" => CountItem,
        "equipment_count" => EquipmentCount,
        "has_any_family" => HasAnyFamily,
        "head_is_in_water" => HeadIsInWater,
        "all_tags" => AllTags,
        "any_tag" => AnyTag,
        "anger_level" => AngerLevel,
        "had_component_group" => HadComponentGroup,
        "player_level" => PlayerLevel,
        _ => Unknown,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathF {
    Abs,
    Sin,
    Cos,
    Asin,
    Acos,
    Atan,
    Atan2,
    Ceil,
    Floor,
    Round,
    Trunc,
    Clamp,
    Exp,
    Ln,
    Lerp,
    LerpRotate,
    InverseLerp,
    Max,
    Min,
    MinAngle,
    Mod,
    Pi,
    Pow,
    Random,
    RandomInteger,
    DieRoll,
    DieRollInteger,
    Sqrt,
    HermiteBlend,
    Sign,
    CopySign,
}

fn math_of(n: &str) -> Option<MathF> {
    use MathF::*;
    Some(match n {
        "abs" => Abs,
        "sin" => Sin,
        "cos" => Cos,
        "asin" => Asin,
        "acos" => Acos,
        "atan" => Atan,
        "atan2" => Atan2,
        "ceil" => Ceil,
        "floor" => Floor,
        "round" => Round,
        "trunc" => Trunc,
        "clamp" => Clamp,
        "exp" => Exp,
        "ln" => Ln,
        "lerp" => Lerp,
        "lerprotate" => LerpRotate,
        "inverse_lerp" => InverseLerp,
        "max" => Max,
        "min" => Min,
        "min_angle" => MinAngle,
        "mod" => Mod,
        "pi" => Pi,
        "pow" => Pow,
        "random" => Random,
        "random_integer" => RandomInteger,
        "die_roll" => DieRoll,
        "die_roll_integer" => DieRollInteger,
        "sqrt" => Sqrt,
        "hermite_blend" => HermiteBlend,
        "sign" => Sign,
        "copy_sign" | "copysign" => CopySign,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum B {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    N(f32),
    S(Sym),
    Q(Q, Box<[Expr]>),
    Var(Scope, Sym),
    Set(Scope, Sym, Box<Expr>),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Bin(B, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// a ? b（else なし → 0）
    If(Box<Expr>, Box<Expr>),
    Coal(Box<Expr>, Box<Expr>),
    M(MathF, Box<[Expr]>),
    /// 複雑な式（文の並び。値は return、無ければ 0）
    Block(Box<[Expr]>),
    /// { 文 } （中で return すれば外まで）
    Scope(Box<[Expr]>),
    Ret(Box<Expr>),
    Loop(Box<Expr>, Box<Expr>),
    Break,
    Continue,
}

/// 評価のときに答えるもの（モブ・ブロック・アイテム）
pub trait Env {
    fn query(&mut self, q: Q, args: &[V]) -> V;
    fn var(&mut self, _scope: Scope, _name: Sym) -> Option<V> {
        None
    }
    fn set_var(&mut self, _scope: Scope, _name: Sym, _v: V) {}
    fn random(&mut self) -> f32;
}

/// 何も答えない（定数だけの式・試験）
pub struct NoEnv(pub u64);

impl Env for NoEnv {
    fn query(&mut self, _q: Q, _a: &[V]) -> V {
        V::N(0.0)
    }
    fn random(&mut self) -> f32 {
        let mut x = self.0 | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }
}

// ---- 字句 ----

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f32),
    Str(String),
    Id(String),
    Op(&'static str),
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    const OPS: [&str; 26] = ["&&", "||", "<=", ">=", "==", "!=", "??", "->", "+", "-", "*", "/", "!", "<", ">", "?", ":", "=", ";", "(", ")", ",", "{", "}", "[", "]"];
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && c.get(i + 1).is_some_and(|x| x.is_ascii_digit())) {
            let st = i;
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            let n: String = c[st..i].iter().collect();
            // 1.0f のような接尾辞
            if i < c.len() && (c[i] == 'f' || c[i] == 'F') {
                i += 1;
            }
            out.push(Tok::Num(n.parse::<f32>().map_err(|_| format!("数が読めない: {n}"))?));
            continue;
        }
        if ch == '\'' || ch == '"' {
            let q = ch;
            i += 1;
            let st = i;
            while i < c.len() && c[i] != q {
                i += 1;
            }
            out.push(Tok::Str(c[st..i.min(c.len())].iter().collect()));
            i += 1;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '.' || c[i] == ':') {
                i += 1;
            }
            let id: String = c[st..i].iter().collect::<String>().to_ascii_lowercase();
            out.push(Tok::Id(id));
            continue;
        }
        let rest: String = c[i..(i + 2).min(c.len())].iter().collect();
        if let Some(op) = OPS.iter().find(|o| rest.starts_with(**o)) {
            out.push(Tok::Op(op));
            i += op.len();
            continue;
        }
        return Err(format!("読めない字: {ch}"));
    }
    Ok(out)
}

// ---- 構文 ----

struct P {
    t: Vec<Tok>,
    i: usize,
    unknown: Vec<String>,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn op(&mut self, o: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(x)) if *x == o) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, o: &str) -> Result<(), String> {
        if self.op(o) {
            Ok(())
        } else {
            Err(format!("{o} が無い"))
        }
    }

    /// 文の並び（`;` 区切り）。stop が来たら止める
    fn stmts(&mut self, stop: Option<&str>) -> Result<(Vec<Expr>, bool), String> {
        let mut v = vec![];
        let mut semi = false;
        loop {
            while self.op(";") {
                semi = true;
            }
            match (self.peek(), stop) {
                (None, _) => break,
                (Some(Tok::Op(x)), Some(s)) if *x == s => break,
                _ => {}
            }
            v.push(self.stmt()?);
            if self.op(";") {
                semi = true;
            } else {
                match (self.peek(), stop) {
                    (None, _) => break,
                    (Some(Tok::Op(x)), Some(s)) if *x == s => break,
                    _ => return Err("文の区切りが無い".into()),
                }
            }
        }
        Ok((v, semi))
    }

    fn stmt(&mut self) -> Result<Expr, String> {
        if let Some(Tok::Id(id)) = self.peek().cloned() {
            match id.as_str() {
                "return" => {
                    self.i += 1;
                    return Ok(Expr::Ret(Box::new(self.expr()?)));
                }
                "break" => {
                    self.i += 1;
                    return Ok(Expr::Break);
                }
                "continue" => {
                    self.i += 1;
                    return Ok(Expr::Continue);
                }
                "loop" => {
                    self.i += 1;
                    self.expect("(")?;
                    let n = self.expr()?;
                    self.expect(",")?;
                    let body = self.expr()?;
                    self.expect(")")?;
                    return Ok(Expr::Loop(Box::new(n), Box::new(body)));
                }
                _ => {}
            }
        }
        self.expr()
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.assign()
    }

    fn assign(&mut self) -> Result<Expr, String> {
        let l = self.ternary()?;
        if self.op("=") {
            let r = self.assign()?;
            return match l {
                Expr::Var(s, n) => Ok(Expr::Set(s, n, Box::new(r))),
                _ => Err("代入の左が変数でない".into()),
            };
        }
        Ok(l)
    }

    fn ternary(&mut self) -> Result<Expr, String> {
        let c = self.coal()?;
        if self.op("?") {
            let a = self.branch()?;
            if self.op(":") {
                let b = self.branch()?;
                return Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)));
            }
            return Ok(Expr::If(Box::new(c), Box::new(a)));
        }
        Ok(c)
    }

    /// ?: の枝（break・continue・return も書ける）
    fn branch(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Some(Tok::Id(x)) if x == "break" || x == "continue" || x == "return") {
            return self.stmt();
        }
        self.ternary()
    }

    fn coal(&mut self) -> Result<Expr, String> {
        let mut l = self.or()?;
        while self.op("??") {
            let r = self.or()?;
            l = Expr::Coal(Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut l = self.and()?;
        while self.op("||") {
            let r = self.and()?;
            l = Expr::Or(Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut l = self.cmp()?;
        while self.op("&&") {
            let r = self.cmp()?;
            l = Expr::And(Box::new(l), Box::new(r));
        }
        Ok(l)
    }

    fn cmp(&mut self) -> Result<Expr, String> {
        let mut l = self.add()?;
        loop {
            let b = if self.op("<=") {
                B::Le
            } else if self.op(">=") {
                B::Ge
            } else if self.op("==") {
                B::Eq
            } else if self.op("!=") {
                B::Ne
            } else if self.op("<") {
                B::Lt
            } else if self.op(">") {
                B::Gt
            } else {
                return Ok(l);
            };
            let r = self.add()?;
            l = Expr::Bin(b, Box::new(l), Box::new(r));
        }
    }

    fn add(&mut self) -> Result<Expr, String> {
        let mut l = self.mul()?;
        loop {
            let b = if self.op("+") {
                B::Add
            } else if self.op("-") {
                B::Sub
            } else {
                return Ok(l);
            };
            let r = self.mul()?;
            l = Expr::Bin(b, Box::new(l), Box::new(r));
        }
    }

    fn mul(&mut self) -> Result<Expr, String> {
        let mut l = self.unary()?;
        loop {
            let b = if self.op("*") {
                B::Mul
            } else if self.op("/") {
                B::Div
            } else {
                return Ok(l);
            };
            let r = self.unary()?;
            l = Expr::Bin(b, Box::new(l), Box::new(r));
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.op("-") {
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.op("+") {
            return self.unary();
        }
        if self.op("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn args(&mut self) -> Result<Vec<Expr>, String> {
        let mut v = vec![];
        if self.op("(") {
            if self.op(")") {
                return Ok(v);
            }
            loop {
                v.push(self.expr()?);
                if self.op(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(v)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Expr::N(n))
            }
            Some(Tok::Str(s)) => {
                self.i += 1;
                Ok(Expr::S(sym(&s)))
            }
            Some(Tok::Op("(")) => {
                self.i += 1;
                let e = self.expr()?;
                self.expect(")")?;
                Ok(e)
            }
            Some(Tok::Op("{")) => {
                self.i += 1;
                let (v, _) = self.stmts(Some("}"))?;
                self.expect("}")?;
                Ok(Expr::Scope(v.into_boxed_slice()))
            }
            Some(Tok::Id(id)) => {
                self.i += 1;
                let (head, rest) = id.split_once('.').unwrap_or((id.as_str(), ""));
                match head {
                    "true" if rest.is_empty() => Ok(Expr::N(1.0)),
                    "false" if rest.is_empty() => Ok(Expr::N(0.0)),
                    "q" | "query" => {
                        let a = self.args()?;
                        let q = q_of(rest);
                        if q == Q::Unknown && !self.unknown.contains(&id) {
                            self.unknown.push(format!("q.{rest}"));
                        }
                        Ok(Expr::Q(q, a.into_boxed_slice()))
                    }
                    "math" => {
                        let a = self.args()?;
                        match math_of(rest) {
                            Some(f) => Ok(Expr::M(f, a.into_boxed_slice())),
                            None => Err(format!("知らない math: {rest}")),
                        }
                    }
                    "v" | "variable" => Ok(Expr::Var(Scope::Var, sym(rest))),
                    "t" | "temp" => Ok(Expr::Var(Scope::Temp, sym(rest))),
                    "c" | "context" => Ok(Expr::Var(Scope::Ctx, sym(rest))),
                    // 配列・ジオメトリ・テクスチャ（クライアントのもの）は 0
                    "array" | "geometry" | "texture" | "material" => Ok(Expr::N(0.0)),
                    "this" => Ok(Expr::N(0.0)),
                    _ => Err(format!("知らない名前: {id}")),
                }
            }
            t => Err(format!("式が読めない: {t:?}")),
        }
    }
}

/// 文字列を木にする（読めなければ Err）。知らない query は unknown に入れる
pub fn parse_with(s: &str, unknown: &mut Vec<String>) -> Result<Expr, String> {
    let t = lex(s)?;
    let mut p = P { t, i: 0, unknown: vec![] };
    let (v, semi) = p.stmts(None)?;
    if p.i < p.t.len() {
        return Err("余りがある".into());
    }
    unknown.append(&mut p.unknown);
    let e = if semi || v.len() != 1 { Expr::Block(v.into_boxed_slice()) } else { v.into_iter().next().unwrap() };
    Ok(fold(e))
}

/// 知らない query を 1 度だけ出す
pub fn parse(s: &str) -> Result<Expr, String> {
    let mut u = vec![];
    let r = parse_with(s, &mut u);
    if !u.is_empty() {
        static SEEN: RwLock<Option<std::collections::HashSet<String>>> = RwLock::new(None);
        let mut g = SEEN.write().unwrap();
        let seen = g.get_or_insert_with(Default::default);
        for x in u {
            if seen.insert(x.clone()) {
                eprintln!("molang: サーバーで答えない query（0 になる）: {x}");
            }
        }
    }
    r
}

/// JSON の値（数・真偽・文字列の式）→ 式。読めなければ None
pub fn from_json(v: &serde_json::Value) -> Option<Expr> {
    match v {
        serde_json::Value::Number(n) => Some(Expr::N(n.as_f64()? as f32)),
        serde_json::Value::Bool(b) => Some(Expr::N(*b as i32 as f32)),
        serde_json::Value::String(s) => match parse(s) {
            Ok(e) => Some(e),
            Err(e) => {
                eprintln!("molang: 読めない式「{s}」: {e}");
                None
            }
        },
        _ => None,
    }
}

fn is_const(e: &Expr) -> bool {
    matches!(e, Expr::N(_) | Expr::S(_))
}

/// 定数だけの所を計算しておく
fn fold(e: Expr) -> Expr {
    let e = match e {
        Expr::Neg(a) => Expr::Neg(Box::new(fold(*a))),
        Expr::Not(a) => Expr::Not(Box::new(fold(*a))),
        Expr::Bin(b, l, r) => Expr::Bin(b, Box::new(fold(*l)), Box::new(fold(*r))),
        Expr::And(l, r) => Expr::And(Box::new(fold(*l)), Box::new(fold(*r))),
        Expr::Or(l, r) => Expr::Or(Box::new(fold(*l)), Box::new(fold(*r))),
        Expr::Cond(c, a, b) => {
            let c = fold(*c);
            if let Expr::N(x) = c {
                return fold(if x != 0.0 { *a } else { *b });
            }
            Expr::Cond(Box::new(c), Box::new(fold(*a)), Box::new(fold(*b)))
        }
        Expr::M(f, a) if !matches!(f, MathF::Random | MathF::RandomInteger | MathF::DieRoll | MathF::DieRollInteger) => Expr::M(f, a.into_vec().into_iter().map(fold).collect()),
        Expr::Q(q, a) => Expr::Q(q, a.into_vec().into_iter().map(fold).collect()),
        x => x,
    };
    let foldable = match &e {
        Expr::Neg(a) | Expr::Not(a) => is_const(a),
        Expr::Bin(_, l, r) | Expr::And(l, r) | Expr::Or(l, r) => is_const(l) && is_const(r),
        Expr::M(f, a) => !matches!(f, MathF::Random | MathF::RandomInteger | MathF::DieRoll | MathF::DieRollInteger) && a.iter().all(is_const),
        _ => false,
    };
    if foldable {
        let v = e.eval(&mut NoEnv(1));
        return match v {
            V::N(x) => Expr::N(x),
            V::S(s) => Expr::S(s),
        };
    }
    e
}

enum Flow {
    Next,
    Ret(V),
    Break,
    Continue,
}

impl Expr {
    /// 値（複雑な式は return の値）
    pub fn eval(&self, env: &mut dyn Env) -> V {
        match self {
            Expr::N(x) => V::N(*x),
            Expr::Block(v) => {
                for s in v.iter() {
                    if let Flow::Ret(r) = s.exec(env) {
                        return r;
                    }
                }
                V::N(0.0)
            }
            _ => self.val(env),
        }
    }

    pub fn num(&self, env: &mut dyn Env) -> f32 {
        match self {
            Expr::N(x) => *x,
            _ => self.eval(env).n(),
        }
    }

    pub fn truth(&self, env: &mut dyn Env) -> bool {
        self.eval(env).b()
    }

    /// 定数ならその値
    pub fn constant(&self) -> Option<f32> {
        if let Expr::N(x) = self {
            Some(*x)
        } else {
            None
        }
    }

    fn exec(&self, env: &mut dyn Env) -> Flow {
        match self {
            Expr::Ret(e) => Flow::Ret(e.val(env)),
            Expr::Break => Flow::Break,
            Expr::Continue => Flow::Continue,
            Expr::Scope(v) => {
                for s in v.iter() {
                    match s.exec(env) {
                        Flow::Next => {}
                        f => return f,
                    }
                }
                Flow::Next
            }
            Expr::Loop(n, body) => {
                let n = (n.val(env).n() as i32).clamp(0, 1024);
                for _ in 0..n {
                    match body.exec(env) {
                        Flow::Break => break,
                        Flow::Ret(r) => return Flow::Ret(r),
                        _ => {}
                    }
                }
                Flow::Next
            }
            // 条件つきの文（a ? { ... }・a ? break）
            Expr::If(c, a) => {
                if c.val(env).b() {
                    a.exec(env)
                } else {
                    Flow::Next
                }
            }
            Expr::Cond(c, a, b) => {
                if c.val(env).b() {
                    a.exec(env)
                } else {
                    b.exec(env)
                }
            }
            e => {
                e.val(env);
                Flow::Next
            }
        }
    }

    fn val(&self, env: &mut dyn Env) -> V {
        match self {
            Expr::N(x) => V::N(*x),
            Expr::S(s) => V::S(*s),
            Expr::Q(q, a) => {
                // 引数は 4 つまで（それより多い query は無い）
                let mut buf = [V::N(0.0); 4];
                let n = a.len().min(4);
                for (i, e) in a.iter().take(4).enumerate() {
                    buf[i] = e.val(env);
                }
                if *q == Q::Noise {
                    let x = if let Some(V::N(x)) = buf.first() { *x } else { 0.0 };
                    let z = if let Some(V::N(z)) = buf.get(1) { *z } else { 0.0 };
                    return V::N(noise2(x as f64, z as f64) as f32);
                }
                env.query(*q, &buf[..n])
            }
            Expr::Var(s, n) => env.var(*s, *n).unwrap_or(V::N(0.0)),
            Expr::Set(s, n, e) => {
                let v = e.val(env);
                env.set_var(*s, *n, v);
                v
            }
            Expr::Neg(a) => V::N(-a.val(env).n()),
            Expr::Not(a) => V::from(!a.val(env).b()),
            Expr::Bin(b, l, r) => {
                let (x, y) = (l.val(env), r.val(env));
                match b {
                    B::Eq => V::from(x == y),
                    B::Ne => V::from(x != y),
                    _ => {
                        let (x, y) = (x.n(), y.n());
                        match b {
                            B::Add => V::N(x + y),
                            B::Sub => V::N(x - y),
                            B::Mul => V::N(x * y),
                            B::Div => V::N(if y == 0.0 { 0.0 } else { x / y }),
                            B::Lt => V::from(x < y),
                            B::Le => V::from(x <= y),
                            B::Gt => V::from(x > y),
                            B::Ge => V::from(x >= y),
                            B::Eq | B::Ne => unreachable!(),
                        }
                    }
                }
            }
            Expr::And(l, r) => V::from(l.val(env).b() && r.val(env).b()),
            Expr::Or(l, r) => V::from(l.val(env).b() || r.val(env).b()),
            Expr::Cond(c, a, b) => {
                if c.val(env).b() {
                    a.val(env)
                } else {
                    b.val(env)
                }
            }
            Expr::If(c, a) => {
                if c.val(env).b() {
                    a.val(env)
                } else {
                    V::N(0.0)
                }
            }
            Expr::Coal(a, b) => match &**a {
                Expr::Var(s, n) => env.var(*s, *n).unwrap_or_else(|| b.val(env)),
                _ => a.val(env),
            },
            Expr::M(f, a) => V::N(math(*f, a, env)),
            Expr::Block(_) => self.eval(env),
            Expr::Scope(_) | Expr::Loop(..) | Expr::Ret(_) | Expr::Break | Expr::Continue => match self.exec(env) {
                Flow::Ret(v) => v,
                _ => V::N(0.0),
            },
        }
    }
}

fn math(f: MathF, a: &[Expr], env: &mut dyn Env) -> f32 {
    let mut x = [0f32; 3];
    for (i, e) in a.iter().take(3).enumerate() {
        x[i] = e.val(env).n();
    }
    let [a0, a1, a2] = x;
    use MathF::*;
    match f {
        Abs => a0.abs(),
        Sin => a0.to_radians().sin(),
        Cos => a0.to_radians().cos(),
        Asin => a0.asin().to_degrees(),
        Acos => a0.acos().to_degrees(),
        Atan => a0.atan().to_degrees(),
        Atan2 => a0.atan2(a1).to_degrees(),
        Ceil => a0.ceil(),
        Floor => a0.floor(),
        Round => a0.round(),
        Trunc => a0.trunc(),
        Clamp => a0.max(a1).min(a2),
        Exp => a0.exp(),
        Ln => a0.ln(),
        Lerp => a0 + (a1 - a0) * a2,
        LerpRotate => {
            let d = (a1 - a0 + 180.0).rem_euclid(360.0) - 180.0;
            a0 + d * a2
        }
        InverseLerp => {
            if a1 == a0 {
                0.0
            } else {
                (a2 - a0) / (a1 - a0)
            }
        }
        Max => a0.max(a1),
        Min => a0.min(a1),
        MinAngle => (a0 + 180.0).rem_euclid(360.0) - 180.0,
        Mod => {
            if a1 == 0.0 {
                0.0
            } else {
                a0 % a1
            }
        }
        Pi => std::f32::consts::PI,
        Pow => a0.powf(a1),
        Random => a0 + env.random() * (a1 - a0),
        RandomInteger => {
            let (lo, hi) = (a0.round() as i32, a1.round() as i32);
            if hi <= lo {
                lo as f32
            } else {
                (lo + (env.random() * (hi - lo + 1) as f32) as i32).min(hi) as f32
            }
        }
        DieRoll => (0..(a0 as i32).clamp(0, 256)).map(|_| a1 + env.random() * (a2 - a1)).sum(),
        DieRollInteger => (0..(a0 as i32).clamp(0, 256))
            .map(|_| {
                let (lo, hi) = (a1.round() as i32, a2.round() as i32);
                (lo + (env.random() * (hi - lo + 1).max(1) as f32) as i32).min(hi.max(lo)) as f32
            })
            .sum(),
        Sqrt => a0.sqrt(),
        HermiteBlend => 3.0 * a0 * a0 - 2.0 * a0 * a0 * a0,
        Sign => {
            if a0 >= 0.0 {
                1.0
            } else {
                -1.0
            }
        }
        CopySign => a0.abs() * if a1 >= 0.0 { 1.0 } else { -1.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct E {
        vars: Vec<(Sym, V)>,
        prop: f32,
    }
    impl Env for E {
        fn query(&mut self, q: Q, a: &[V]) -> V {
            match q {
                Q::Property => V::N(self.prop),
                Q::Health => V::N(a.len() as f32 + 7.0),
                _ => V::N(0.0),
            }
        }
        fn var(&mut self, _s: Scope, n: Sym) -> Option<V> {
            self.vars.iter().find(|x| x.0 == n).map(|x| x.1)
        }
        fn set_var(&mut self, _s: Scope, n: Sym, v: V) {
            if let Some(x) = self.vars.iter_mut().find(|x| x.0 == n) {
                x.1 = v;
            } else {
                self.vars.push((n, v));
            }
        }
        fn random(&mut self) -> f32 {
            0.5
        }
    }

    fn ev(s: &str, prop: f32) -> f32 {
        parse(s).unwrap().eval(&mut E { vars: vec![], prop }).n()
    }

    #[test]
    fn basics() {
        assert_eq!(ev("1 + 2 * 3", 0.0), 7.0);
        assert_eq!(ev("(1 + 2) * 3", 0.0), 9.0);
        assert_eq!(ev("-2 * -3", 0.0), 6.0);
        assert_eq!(ev("math.clamp(5, 0, 3)", 0.0), 3.0);
        assert_eq!(ev("math.sin(90)", 0.0), 1.0);
        assert_eq!(ev("q.property('a:b') < 9 ? q.property('a:b') + 1 : 0", 3.0), 4.0);
        assert_eq!(ev("q.property('a:b') < 9 ? q.property('a:b') + 1 : 0", 9.0), 0.0);
        assert_eq!(ev("Query.Health", 0.0), 7.0);
        assert_eq!(ev("q.health(1, 2)", 0.0), 9.0);
        assert_eq!(ev("v.x = 3; v.y = v.x * 2; return v.y + 1;", 0.0), 7.0);
        assert_eq!(ev("v.x = 3;", 0.0), 0.0);
        assert_eq!(ev("'abc' == 'abc'", 0.0), 1.0);
        assert_eq!(ev("'abc' == 'abd'", 0.0), 0.0);
        assert_eq!(ev("t.n = 0; loop(10, { t.n = t.n + 1; t.n >= 4 ? break; }); return t.n;", 0.0), 4.0);
        assert_eq!(ev("v.missing ?? 5", 0.0), 5.0);
        assert_eq!(ev("1 ? 2", 0.0), 2.0);
        assert_eq!(ev("0 ? 2", 0.0), 0.0);
        assert_eq!(ev("!0 && 1 || 0", 0.0), 1.0);
        assert_eq!(ev("math.random_integer(2, 2)", 0.0), 2.0);
        assert_eq!(ev("q.is_baby ? 0 : 5", 0.0), 5.0);
        assert_eq!(ev("true", 0.0), 1.0);
        // 定数は読み込みのときに計算
        assert_eq!(parse("2 * (3 + 4) / 7").unwrap(), Expr::N(2.0));
        assert_eq!(parse("1.5f").unwrap(), Expr::N(1.5));
        assert!(parse("q.unknown_thing_xyz + 1").is_ok());
        assert!(parse("1 +").is_err());
    }
}

/// query.noise の Simplex（種 2345）。1 度だけ作る
pub fn noise2(x: f64, z: f64) -> f64 {
    static N: std::sync::OnceLock<crate::worldgen::end::Simplex> = std::sync::OnceLock::new();
    N.get_or_init(|| crate::worldgen::end::Simplex::new(&mut crate::worldgen::rand::Legacy::new(2345))).get2(x, z)
}
