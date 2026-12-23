//! 村人の取引。表は BDS の trading/economy_trades/*.json（tools/mobs-from-bp.py で mobs.json の trade_tables に入れる）。
//!
//! 流れ（BDS と同じ「新しい取引の画面」）:
//! 1. 村人に触る → 取引の中身（Offers の NBT）を UpdateTrade で送る。クライアントが画面を開く。
//! 2. クライアントは材料を取引の入れ物（UI の窓の 4・5 番）へ置き、ItemStackRequest の CraftRecipe（番号は Offer の netId）
//!    ＋ Consume（材料）＋ できた物を持ち物へ、を 1 つの要求で送る（inventory.rs が処理）。
//! 3. 通ったら、使った回数・村人の経験・プレイヤーの経験値を足し、UpdateTrade を送り直す（使い切った取引はクライアントが鍵を掛ける）。
//!
//! 値段（Java と同じ式。Bedrock も同じ考え方）:
//! - 需要: 補充のたびに demand += 使った回数 - 残りの回数。値段 = 元 + max(0, floor(元 × demand × price_multiplier))。
//! - 治した村人（ゾンビ村人を治す。villager.rs）: 評判 = min(20×回数,100)×5 + min(25×回数,200)、値段 -= floor(評判 × price_multiplier)。全員に効く（Bedrock）。
//! - 村の英雄の効果: 値段 -= max(1, floor((0.3 + 0.0625×(レベル-1)) × 元))。
//! - 1 より下・64 より上にはしない。クライアントへは計算した値（demand 0）を送り、確かめもその値で行う（OpenTrade）。
//!
//! - 噂の評判（vlife.rs）: 値段 -= floor(max(0, 評判) × price_multiplier)（統合版は悪評で値上がりしない）。評判は画面を開いたときの値で、開いている間は変えない。
//!
//! 品の functions（表のまま）: enchant_with_levels（道具・防具。enchant.rs の enchant_with_levels）・
//! enchant_book_for_trading（エンチャントの本。費用 = base_cost + 0〜base_random_cost + レベル×per_level_cost + 0〜レベル×per_level_random_cost、宝は 2 倍、64 まで → 1 つ目のエメラルドの数）・
//! exploration_map（探検家の地図: 構造物の場所はまだ分からないので、村人のまわりを中心にした縮尺 2 の地図に行き先の名前を付ける。maps.rs）・
//! random_aux_value。choice の is_mark_variant は村人の種類（mark_variant 0 = 平原）で選ぶ。
//! set_potion（矢師の効能付きの矢。矢の値 = ポーションの番号 + 1）・random_dye（革細工の染めた革）。
//! 未: 探検家の地図の行き先の印。

use crate::game::items::{Rng, Stack, Tables};
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::packet;
use serde_json::Value as J;

/// 取引の番号（CraftRecipe の recipe）。作業台のレシピの番号と重ならないよう大きくする。
pub const NET_ID_BASE: u32 = 1_000_000;

/// 段ごとに要る経験（BDS: 見習い 0・10・70・150・250）
const TIER_EXP: [i32; 5] = [0, 10, 70, 150, 250];

#[derive(Clone, Debug, Default)]
struct ItemDef {
    name: String,
    meta: u32,
    qty: (i32, i32),
    /// random_aux_value（色違いなど）
    aux: Option<(u32, u32)>,
    /// どれか 1 つ（choice）
    choice: Vec<ItemDef>,
    /// 品の functions
    funcs: Vec<Func>,
    /// choice の filters の is_mark_variant（空 = どれでも）
    marks: Vec<i32>,
}

/// 品に付ける function（表の functions）
#[derive(Clone, Debug)]
enum Func {
    EnchantLevels { lo: i32, hi: i32, treasure: bool },
    EnchantBook { base: i32, base_rand: i32, per_level: i32, per_level_rand: i32 },
    Map { dest: String },
    /// set_potion（ポーションの番号）
    Potion(u32),
    /// random_dye（染料 1 つの色）
    RandomDye,
}

#[derive(Clone, Debug, Default)]
struct TradeDef {
    wants: Vec<ItemDef>,
    /// 1 つ目の材料の price_multiplier（値段の上下の強さ）
    mult: f32,
    mult_b: f32,
    gives: ItemDef,
    trader_exp: i32,
    max_uses: i32,
    reward_exp: bool,
}

#[derive(Clone, Debug, Default)]
struct Group {
    select: usize,
    trades: Vec<TradeDef>,
}

#[derive(Clone, Debug, Default)]
struct Tier {
    /// 段に要る経験（表の total_exp_required。村人の表は TIER_EXP と同じ・行動パックの表は TradeState.need で使う）
    need: i32,
    groups: Vec<Group>,
}

#[derive(Clone, Debug, Default)]
pub struct TradeTable {
    tiers: Vec<Tier>,
}

/// i 番めの材料の price_multiplier。選ぶ材料（choice）は中に書いてある（羊飼いの羊毛・染料、漁師のボート = 0.05）。
/// どこにも無ければ 0（行商人の取引。どちらも BDS 1.26.70.3 の村人の NBT で確認）
fn price_mult(tr: &J, i: usize) -> f32 {
    let Some(w) = tr.get("wants").and_then(|x| x.as_array()).and_then(|a| a.get(i)) else { return 0.0 };
    let inner = || w.get("choice").and_then(|c| c.as_array()).and_then(|c| c.first()).and_then(|c| c.get("price_multiplier"));
    w.get("price_multiplier").or_else(inner).and_then(|x| x.as_f64()).unwrap_or(0.0) as f32
}

fn item_def(v: &J) -> ItemDef {
    if let Some(c) = v.get("choice").and_then(|x| x.as_array()) {
        return ItemDef { choice: c.iter().map(item_def).collect(), qty: (1, 1), ..Default::default() };
    }
    // filters の is_mark_variant（村人の種類で選ぶ）
    let mut marks = vec![];
    fn walk(f: &J, out: &mut Vec<i32>) {
        match f {
            J::Object(o) => {
                if o.get("test").and_then(|x| x.as_str()) == Some("is_mark_variant") {
                    if let Some(v) = o.get("value").and_then(|x| x.as_i64()) {
                        out.push(v as i32);
                    }
                }
                for x in o.values() {
                    walk(x, out);
                }
            }
            J::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    if let Some(f) = v.get("filters") {
        walk(f, &mut marks);
    }
    let raw = v.get("item").and_then(|x| x.as_str()).unwrap_or("");
    // "minecraft:dye:0" → 名前と meta
    let mut parts: Vec<&str> = raw.split(':').collect();
    let mut meta = 0;
    let mut explicit = false;
    if parts.len() >= 3 || (parts.len() == 2 && parts[1].chars().all(|c| c.is_ascii_digit())) {
        if let Ok(m) = parts.last().unwrap().parse::<u32>() {
            meta = m;
            explicit = true;
            parts.pop();
        }
    }
    let mut name = parts.join(":");
    if !name.contains(':') {
        name = format!("minecraft:{name}");
    }
    let qty = match v.get("quantity") {
        Some(J::Number(n)) => {
            let x = n.as_i64().unwrap_or(1) as i32;
            (x, x)
        }
        Some(q @ J::Object(_)) => (q.get("min").and_then(|x| x.as_i64()).unwrap_or(1) as i32, q.get("max").and_then(|x| x.as_i64()).unwrap_or(1) as i32),
        _ => (1, 1),
    };
    let mut aux = None;
    let mut funcs = vec![];
    let num = |f: &J, k: &str| f.get(k).and_then(|x| x.as_i64()).unwrap_or(0) as i32;
    for f in v.get("functions").and_then(|x| x.as_array()).into_iter().flatten() {
        match f.get("function").and_then(|x| x.as_str()) {
            Some("enchant_with_levels") => {
                let l = f.get("levels");
                let (lo, hi) = match l {
                    Some(J::Number(n)) => (n.as_i64().unwrap_or(5) as i32, n.as_i64().unwrap_or(5) as i32),
                    Some(o) => (num(o, "min"), num(o, "max")),
                    None => (5, 5),
                };
                funcs.push(Func::EnchantLevels { lo, hi: hi.max(lo), treasure: f.get("treasure").and_then(|x| x.as_bool()).unwrap_or(false) });
            }
            Some("enchant_book_for_trading") => {
                funcs.push(Func::EnchantBook { base: num(f, "base_cost"), base_rand: num(f, "base_random_cost"), per_level: num(f, "per_level_cost"), per_level_rand: num(f, "per_level_random_cost") });
            }
            Some("set_potion") => funcs.extend(super::defs::potion_meta(f.get("id").and_then(|x| x.as_str()).unwrap_or("")).map(Func::Potion)),
            Some("random_dye") => funcs.push(Func::RandomDye),
            Some("exploration_map") => funcs.push(Func::Map { dest: f.get("destination").and_then(|x| x.as_str()).unwrap_or("").to_string() }),
            _ => {}
        }
        if f.get("function").and_then(|x| x.as_str()) == Some("random_aux_value") {
            let vals = f.get("values");
            let lo = vals.and_then(|x| x.get("min")).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let hi = vals.and_then(|x| x.get("max")).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            aux = Some((lo, hi));
        }
    }
    // 品の名前に値が書いてあれば random_aux_value は効かない（BDS 1.26.70.3: suspicious_stew:0 は 10 体とも 0）
    if explicit {
        aux = None;
    }
    ItemDef { name, meta, qty, aux, choice: vec![], funcs, marks }
}

impl TradeTable {
    pub fn parse(v: &J) -> Self {
        let mut tiers = vec![];
        for (i, t) in v.get("tiers").and_then(|x| x.as_array()).into_iter().flatten().enumerate() {
            let need = t.get("total_exp_required").and_then(|x| x.as_i64()).map(|x| x as i32).unwrap_or(TIER_EXP[i.min(4)]);
            let trade = |tr: &J| TradeDef {
                wants: tr.get("wants").and_then(|x| x.as_array()).into_iter().flatten().map(item_def).collect(),
                mult: price_mult(tr, 0),
                mult_b: price_mult(tr, 1),
                gives: tr.get("gives").and_then(|x| x.as_array()).and_then(|a| a.first()).map(item_def).unwrap_or_default(),
                trader_exp: tr.get("trader_exp").and_then(|x| x.as_i64()).unwrap_or(1) as i32,
                max_uses: tr.get("max_uses").and_then(|x| x.as_i64()).unwrap_or(12) as i32,
                reward_exp: tr.get("reward_exp").and_then(|x| x.as_bool()).unwrap_or(true),
            };
            let mut groups = vec![];
            if let Some(gs) = t.get("groups").and_then(|x| x.as_array()) {
                for g in gs {
                    let trades: Vec<TradeDef> = g.get("trades").and_then(|x| x.as_array()).into_iter().flatten().map(trade).collect();
                    let select = g.get("num_to_select").and_then(|x| x.as_u64()).map(|x| x as usize).unwrap_or(trades.len());
                    groups.push(Group { select, trades });
                }
            } else if let Some(ts) = t.get("trades").and_then(|x| x.as_array()) {
                let trades: Vec<TradeDef> = ts.iter().map(trade).collect();
                groups.push(Group { select: trades.len(), trades });
            }
            tiers.push(Tier { need, groups });
        }
        Self { tiers }
    }

    /// 1 段目（novice）の取引で受け取る物（wants。choice の中も）に name があるか。
    /// まだ取引の画面を開いていない（取引を作っていない）村人の behavior.trade_interest で使う（ai.rs の villager_think。#1545）
    pub fn first_tier_wants(&self, name: &str) -> bool {
        fn has(d: &ItemDef, name: &str) -> bool {
            d.name == name || d.choice.iter().any(|c| has(c, name))
        }
        self.tiers.first().is_some_and(|t| t.groups.iter().any(|g| g.trades.iter().any(|tr| tr.wants.iter().any(|w| has(w, name)))))
    }

    /// 段ごとに要る経験（表の total_exp_required）
    pub fn needs(&self) -> Vec<i32> {
        self.tiers.iter().map(|t| t.need).collect()
    }
}

/// 1 つの取引（村人ごとに一度決めて保存する）。
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub a: Stack,
    pub b: Option<Stack>,
    pub sell: Stack,
    pub uses: i32,
    pub max_uses: i32,
    pub tier: i32,
    pub trader_exp: i32,
    pub reward_exp: bool,
    /// 需要（補充のたびに変わる。値段が上がる）
    pub demand: i32,
    /// price_multiplier
    pub mult: f32,
    /// 2 つ目の品の price_multiplier（BDS も送る。値段の計算には使っていない＝需要で B が上がるかは測っていない）
    pub mult_b: f32,
}

/// 治療の割引が効く上限（BDS の LowTierCuredDiscount・HighTierCuredDiscount の大きさ）。
/// BDS 1.26.70.3: 治した村人は -25・-20、そばの村人は -25・0 になる。欄の値を -300・-30 にしても -25・-20 と同じ値段だった（何度治しても増えない）
pub const CURE_CAP: [i32; 2] = [25, 20];

/// 値段を付けた写し（需要・治療・村の英雄）。cure = 治療の割引（BDS の欄。0 か負）、hero = 村の英雄のレベル（0 = なし）。
pub fn priced(o: &Offer, cure: [i32; 2], hero: i32, rep: i32) -> Offer {
    let base = o.a.count as i32;
    let mut p = base + ((base as f32 * o.mult * o.demand as f32).floor() as i32).max(0);
    // 統合版は悪い評判で値上がりしない（minecraft.wiki Trading: 式の max(0, r)。値上がりは Java だけ）
    if rep > 0 {
        p -= (rep as f32 * o.mult).floor() as i32;
    }
    // 治療の割引（BDS 1.26.70.3 で測った: 値段 -= floor((Low + High×5) × price multiplier)。どの段の取引にも同じく効く。
    //   Low -25・High -20 → 倍率 0.05 で 6 下がる（18→12）。Low -25 だけ → 1。Low -10・High -8 → 2。下限 1 個）
    if cure != [0, 0] {
        let low = (-cure[0]).clamp(0, CURE_CAP[0]);
        let high = (-cure[1]).clamp(0, CURE_CAP[1]);
        p -= ((low + high * 5) as f32 * o.mult).floor() as i32;
    }
    if hero > 0 {
        let k = ((0.3 + 0.0625 * (hero - 1) as f32) * base as f32).floor() as i32;
        p -= k.max(1);
    }
    let mut x = o.clone();
    x.a.count = p.clamp(1, 64) as u8;
    x
}

/// 村人の取引の状態。
#[derive(Clone, Debug, Default)]
pub struct TradeState {
    pub offers: Vec<Offer>,
    /// 村人の経験（段が上がる）
    pub exp: i32,
    /// 最後に補充した時（モブの age）
    pub restocked: u64,
    /// 段ごとに要る経験（表の total_exp_required。空 = 村人と同じ 0・10・70・150・250）
    pub need: Vec<i32>,
}

impl TradeState {
    /// 今の段（0 見習い〜4 達人）
    pub fn tier(&self) -> i32 {
        let need: &[i32] = if self.need.is_empty() { &TIER_EXP } else { &self.need };
        need.iter().rposition(|&e| self.exp >= e).unwrap_or(0) as i32
    }
    /// 今の段までの取引（番号つき）
    pub fn visible(&self) -> impl Iterator<Item = (usize, &Offer)> {
        let t = self.tier();
        self.offers.iter().enumerate().filter(move |(_, o)| o.tier <= t)
    }
    /// 今の段までの、値段を付けた取引（その人に見せる・確かめる写し）
    pub fn view(&self, cure: [i32; 2], hero: i32, rep: i32) -> Vec<(usize, Offer)> {
        self.visible().map(|(i, o)| (i, priced(o, cure, hero, rep))).collect()
    }
    /// 補充（使った回数を 0 に戻し、需要を更新する）。変わった取引があれば true。
    ///
    /// 需要は品ごとに max(0, 需要 + 使った回数 - 残りの回数)。1 つも売れていなくても下がる
    /// （BDS 1.26.70.3 の実測 12/23 #1545: 最大 16 回の粘土の需要 48 → 補充のたびに 32 → 16 → 0、マイナスの需要は次の補充で 0）。
    /// 前は「売れた品が無ければ何もしない・マイナスにもなる」で、一度上がった値段がだれも取引しないかぎり戻らず、
    /// 治療の割引があっても元の値段のままに見えた（12/6 に入れたときから。理由の記録は無い）
    pub fn restock(&mut self) -> bool {
        let mut changed = false;
        for o in &mut self.offers {
            let d = (o.demand + o.uses - (o.max_uses - o.uses)).max(0);
            changed |= d != o.demand || o.uses != 0;
            (o.demand, o.uses) = (d, 0);
        }
        changed
    }
}

/// 取引を作るときのまわり（地図を作る・村人の種類）
pub struct Ctx<'a> {
    pub t: &'a Tables,
    pub shared: Option<&'a crate::game::session::Shared>,
    /// 村人の位置（地図の中心）・次元
    pub pos: [f32; 3],
    pub dim: i32,
    /// 村人の種類（mark_variant。0 = 平原）
    pub mark: i32,
    /// enchant_book_for_trading が決めたエメラルドの数（1 つ目の材料へ）
    cost: Option<i32>,
    cost_add: i32,
}

impl<'a> Ctx<'a> {
    pub fn new(t: &'a Tables) -> Self {
        Ctx { t, shared: None, pos: [0.0; 3], dim: 0, mark: 0, cost: None, cost_add: 0 }
    }
}

fn make(cx: &mut Ctx, d: &ItemDef, rng: &mut Rng) -> Option<Stack> {
    let t = cx.t;
    if !d.choice.is_empty() {
        let ok: Vec<&ItemDef> = d.choice.iter().filter(|c| c.marks.is_empty() || c.marks.contains(&cx.mark)).collect();
        if ok.is_empty() {
            return None;
        }
        let pick = ok[(rng.next() % ok.len() as u64) as usize];
        return make(cx, pick, rng);
    }
    let meta = match d.aux {
        Some((lo, hi)) => lo + (rng.next() % (hi.saturating_sub(lo) + 1) as u64) as u32,
        None => d.meta,
    };
    // 昔の名前を今の名前に（表は昔の名前のまま: dye:4 = ラピスラズリ・fish・muttonRaw など。defs::modern_name）
    let (name, meta) = super::defs::modern_name(t, d.name.clone(), meta);
    let name = name.as_str();
    let info = t.by_name(name)?;
    let count = rng.range(d.qty.0, d.qty.1.max(d.qty.0)).clamp(1, info.max_count.max(1) as i32) as u8;
    let mut st = Stack { id: info.id, meta, count, block_rid: t.item_block(name, meta), nbt: None, stack_id: 0 };
    for f in &d.funcs {
        match f {
            Func::EnchantLevels { lo, hi, treasure } => {
                let lv = rng.range(*lo, *hi);
                // エメラルドの数に選んだレベルが足される（BDS 1.26.70.3: 行商人の鉄のツルハシ = 1 + 5〜19。wiki の 6〜20 と同じ）
                cx.cost_add = lv;
                st = crate::game::enchant::enchant_with_levels(t, &st, lv, *treasure, rng);
            }
            Func::EnchantBook { base, base_rand, per_level, per_level_rand } => {
                let (book, cost) = enchanted_book(t, rng, *base, *base_rand, *per_level, *per_level_rand)?;
                st = book;
                cx.cost = Some(cost);
            }
            Func::Map { dest } => {
                let sh = cx.shared?;
                st = crate::game::maps::explorer_map(sh, cx.dim, cx.pos, dest)?;
            }
            // 矢の値はポーションの番号 + 1（0 = ただの矢）
            Func::Potion(p) => st.meta = if name == "minecraft:arrow" { p + 1 } else { *p },
            Func::RandomDye => {
                let c = random_dye(rng);
                let mut tag = st.nbt.take().unwrap_or_default();
                tag.insert("customColor", Value::Int((0xFF00_0000 | c) as i32));
                st.nbt = Some(tag);
            }
        }
    }
    Some(st)
}

/// 染めた革の色。1〜3 色の平均（BDS 1.26.70.3 の革細工師の品 73 個: 1 色 44・2 色 23・3 色 6、どれも色ごとの平均で端数は切り捨て。
/// 割合は 2 色目 30%・3 色目 20%（Java の表の決まり）で合う。白は F0F0F0）
fn random_dye(rng: &mut Rng) -> u32 {
    let n = 1 + (rng.next() % 10 < 3) as u32 + (rng.next() % 10 < 2) as u32;
    let mut sum = [0u32; 3];
    for _ in 0..n {
        let c = match crate::game::craft_special::DYE_RGB[(rng.next() % 16) as usize] {
            0xF9FFFE => 0xF0F0F0,
            c => c,
        };
        sum = [sum[0] + ((c >> 16) & 255), sum[1] + ((c >> 8) & 255), sum[2] + (c & 255)];
    }
    (sum[0] / n) << 16 | (sum[1] / n) << 8 | (sum[2] / n)
}

/// 取引のエンチャントの本（統合版: 魂の速さ・スニーク速度上昇・風爆は出ない。呪いと修繕は出る）。(本, エメラルドの数)
fn enchanted_book(t: &Tables, rng: &mut Rng, base: i32, base_rand: i32, per_level: i32, per_level_rand: i32) -> Option<(Stack, i32)> {
    use crate::game::enchant::DEFS;
    let cands: Vec<&crate::game::enchant::Def> = DEFS.iter().filter(|d| !matches!(d.id, 36 | 37 | 38)).collect();
    let d = cands[(rng.next() % cands.len() as u64) as usize];
    let lvl = rng.range(1, d.max.max(1));
    let mut cost = base + rng.range(0, base_rand.max(0)) + lvl * per_level + rng.range(0, (lvl * per_level_rand).max(0));
    if d.treasure {
        cost *= 2;
    }
    let book = t.by_name("minecraft:book")?;
    let st = Stack { id: book.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
    Some((crate::game::enchant::apply_table(t, &st, &[(d.id, lvl)]), cost.clamp(1, 64)))
}

/// 表から、段ごとに組の num_to_select 個を選んで取引を作る。
pub fn generate(table: &TradeTable, cx: &mut Ctx, rng: &mut Rng) -> Vec<Offer> {
    let mut out = vec![];
    for (ti, tier) in table.tiers.iter().enumerate() {
        for g in &tier.groups {
            let mut idx: Vec<usize> = (0..g.trades.len()).collect();
            // 選ぶ（並べ替えて先頭から）
            for i in (1..idx.len()).rev() {
                let j = (rng.next() % (i as u64 + 1)) as usize;
                idx.swap(i, j);
            }
            // 作れない品（choice の is_mark_variant がこの村人に合わない旗など）は飛ばして、select 個そろうまで次を見る（BDS の選び方は確かめていない）
            let mut picked = 0;
            for &i in idx.iter() {
                if picked >= g.select {
                    break;
                }
                let d = &g.trades[i];
                if !d.gives.choice.is_empty() && !d.gives.choice.iter().any(|c| c.marks.is_empty() || c.marks.contains(&cx.mark)) {
                    continue;
                }
                // 売る物を先に作る（エンチャントの本は値段を決める）
                cx.cost = None;
                cx.cost_add = 0;
                let Some(sell) = make(cx, &d.gives, rng) else { continue };
                let Some(mut a) = d.wants.first().and_then(|w| make(cx, w, rng)) else { continue };
                if let Some(c) = cx.cost.take() {
                    if cx.t.name(a.id) == "minecraft:emerald" {
                        a.count = c.clamp(1, 64) as u8;
                    }
                }
                if cx.cost_add > 0 && cx.t.name(a.id) == "minecraft:emerald" {
                    a.count = (a.count as i32 + cx.cost_add).clamp(1, 64) as u8;
                }
                let b = d.wants.get(1).and_then(|w| make(cx, w, rng));
                out.push(Offer { a, b, sell, uses: 0, max_uses: d.max_uses, tier: ti as i32, trader_exp: d.trader_exp, reward_exp: d.reward_exp, demand: 0, mult: d.mult, mult_b: d.mult_b });
                picked += 1;
            }
        }
    }
    out
}

fn item_nbt(s: &Stack, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let mut c = crate::game::inventory::stack_to_nbt(s, 0, t, blocks);
    c.0.retain(|(k, _)| k != "Slot");
    c
}

fn empty_nbt() -> Compound {
    let mut c = Compound::new();
    c.insert("Count", Value::Byte(0));
    c.insert("Damage", Value::Short(0));
    c.insert("Name", Value::String(String::new()));
    c.insert("WasPickedUp", Value::Byte(0));
    c
}

/// Offers の NBT（UpdateTrade と保存で同じ形。BDS の Offers）。
/// 保存は全部（元の値段と需要）、クライアントへは view（値段を付けた写し、需要は 0 で送る）。
/// 統合版の取引の窓に送る一覧（UpdateTrade）。BDS 1.26.70.3 と同じく:
/// - 今の段より上の取引も全部送る（クライアントが鍵をかけて見せる。12/14 までは今の段までだった）
/// - buyA の数は値段を付けた数、buyCountA は元の数（割引の表示＝元の数に線を引く。12/14 までは両方とも値段を付けた数）
/// - B の無い取引は buyB を書かない
///
/// 取引できるのは今の段まで（OpenTrade.offers は TradeState::view のまま。inventory.rs の取引の確かめと Java の窓が使う）
pub fn client_offers_nbt(st: &TradeState, cure: [i32; 2], hero: i32, rep: i32, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let all: Vec<(usize, Offer)> = st.offers.iter().enumerate().map(|(i, o)| (i, priced(o, cure, hero, rep))).collect();
    let base: Vec<u8> = st.offers.iter().map(|o| o.a.count).collect();
    offers_nbt(&all, Some(&base), t, blocks)
}

/// base = クライアントへ送るときの元の数（取引の番号ごと）。None は保存用
fn offers_nbt(list: &[(usize, Offer)], base: Option<&[u8]>, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let for_client = base.is_some();
    let mut recipes = vec![];
    for (i, o) in list {
        let mut r = Compound::new();
        r.insert("buyA", Value::Compound(item_nbt(&o.a, t, blocks)));
        r.insert("buyCountA", Value::Int(base.and_then(|b| b.get(*i)).copied().unwrap_or(o.a.count) as i32));
        if !for_client || o.b.is_some() {
            r.insert("buyB", Value::Compound(o.b.as_ref().map(|b| item_nbt(b, t, blocks)).unwrap_or_else(empty_nbt)));
        }
        r.insert("buyCountB", Value::Int(o.b.as_ref().map(|b| b.count as i32).unwrap_or(0)));
        // 需要はクライアントにもそのまま送る（BDS 1.26.70.3: 需要 10 の粘土 10 個 → buyA 14・buyCountA 10・demand 10。12/14 までは 0 を送っていた）
        r.insert("demand", Value::Int(o.demand));
        r.insert("maxUses", Value::Int(o.max_uses));
        r.insert("netId", Value::Int((NET_ID_BASE + *i as u32) as i32));
        r.insert("priceMultiplierA", Value::Float(o.mult));
        r.insert("priceMultiplierB", Value::Float(o.mult_b));
        r.insert("rewardExp", Value::Byte(o.reward_exp as i8));
        r.insert("sell", Value::Compound(item_nbt(&o.sell, t, blocks)));
        r.insert("tier", Value::Int(o.tier));
        r.insert("traderExp", Value::Int(o.trader_exp));
        r.insert("uses", Value::Int(o.uses));
        recipes.push(Value::Compound(r));
    }
    let mut c = Compound::new();
    c.insert("Recipes", Value::List(10, recipes));
    let req: Vec<Value> = TIER_EXP
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            let mut x = Compound::new();
            x.insert(i.to_string(), Value::Int(e));
            Value::Compound(x)
        })
        .collect();
    c.insert("TierExpRequirements", Value::List(10, req));
    c
}

/// 保存用（全部・元の値段）
pub fn offers_save_nbt(st: &TradeState, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let all: Vec<(usize, Offer)> = st.offers.iter().cloned().enumerate().collect();
    offers_nbt(&all, None, t, blocks)
}

/// 保存した Offers から戻す。
pub fn offers_from_nbt(c: &Compound, t: &Tables) -> Vec<Offer> {
    let mut out = vec![];
    let Some(Value::List(_, l)) = c.get("Recipes") else { return out };
    for r in l {
        let Value::Compound(r) = r else { continue };
        let stack = |k: &str, n: &str| -> Option<Stack> {
            let mut s = crate::game::inventory::stack_from_nbt(r.compound(k)?, t)?.1;
            // BDS が保存した買い取りの品は Damage 32767（どの値でもよい印）。そのまま読むと meta 32767 を求め、
            // 持ち物の物（meta 0）と合わず取引を必ず断っていた（12/14 Earth の村人。BDS から変換したもの）
            if s.meta == 32767 || s.meta == u32::MAX {
                s.meta = 0;
            }
            if let Some(c) = r.int(n) {
                s.count = c.clamp(1, 255) as u8;
            }
            Some(s)
        };
        let (Some(a), Some(sell)) = (stack("buyA", "buyCountA"), stack("sell", "")) else { continue };
        out.push(Offer {
            a,
            b: stack("buyB", "buyCountB").filter(|_| r.int("buyCountB").unwrap_or(0) > 0),
            sell,
            uses: r.int("uses").unwrap_or(0) as i32,
            max_uses: r.int("maxUses").unwrap_or(12) as i32,
            tier: r.int("tier").unwrap_or(0) as i32,
            trader_exp: r.int("traderExp").unwrap_or(1) as i32,
            reward_exp: r.int("rewardExp").unwrap_or(1) != 0,
            demand: r.int("demand").unwrap_or(0) as i32,
            mult: match r.get("priceMultiplierA") {
                Some(Value::Float(f)) => *f,
                _ => 0.05,
            },
            mult_b: match r.get("priceMultiplierB") {
                Some(Value::Float(f)) => *f,
                _ => 0.0,
            },
        });
    }
    out
}

/// UpdateTrade（packet/update_trade.go。窓の種類 15 = 取引）
#[allow(clippy::too_many_arguments)]
pub fn update_trade(window: u8, tier: i32, villager: i64, player: i64, name: &str, offers: &Compound) -> Vec<u8> {
    packet(80, |w| {
        w.u8(window).u8(15).vari32(0).vari32(tier).vari64(villager).vari64(player).string(name).bool(true).bool(true);
        crate::proto::nbt::write_root(w, crate::proto::nbt::Enc::Network, "", &Value::Compound(offers.clone()));
    })
}

/// プレイヤーが開いている取引（Session が持つ。ItemStackRequest の確かめに使う写し）。
#[derive(Clone, Debug)]
pub struct OpenTrade {
    pub villager: u64,
    pub window: u8,
    /// 番号（netId - NET_ID_BASE）→ 取引。今の段まで
    pub offers: Vec<(usize, Offer)>,
    /// 村人の経験（Java の取引の窓の段と目盛り）
    pub exp: i32,
    /// 開いたときの評判（噂）。画面を開いている間は値段をこれで決める（取引で増える評判は、次に開いたときから値段に効く。
    /// 前は取引のたびに評判を読み直して送り直し、取引の途中で値段が下がっていた。12/21 運営の報告「残り 2 回ほどで少し安くなる」）
    pub rep: i32,
}

impl OpenTrade {
    pub fn find(&self, net_id: u32) -> Option<&Offer> {
        let i = net_id.checked_sub(NET_ID_BASE)? as usize;
        self.offers.iter().find(|(k, _)| *k == i).map(|(_, o)| o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BDS が保存した Offers（buyA の Damage 32767・buyCountA は元の数・buyA の Count は需要込み）を読む（12/14）
    #[test]
    fn bds_offers_wildcard_damage() {
        use crate::proto::nbt::{Compound, Value};
        let t = crate::game::items::Tables::load(&crate::data::vanilla_items());
        let item = |n: &str, c: i8, d: i16| Compound::new().with("Name", Value::String(n.into())).with("Count", Value::Byte(c)).with("Damage", Value::Short(d)).with("WasPickedUp", Value::Byte(0));
        let r = Compound::new()
            .with("buyA", Value::Compound(item("minecraft:paper", 30, 32767)))
            .with("buyCountA", Value::Int(24))
            .with("buyCountB", Value::Int(0))
            .with("demand", Value::Int(5))
            .with("maxUses", Value::Int(16))
            .with("priceMultiplierA", Value::Float(0.05))
            .with("rewardExp", Value::Byte(1))
            .with("sell", Value::Compound(item("minecraft:emerald", 1, 0)))
            .with("tier", Value::Int(0))
            .with("traderExp", Value::Int(2))
            .with("uses", Value::Int(3));
        let c = Compound::new().with("Recipes", Value::List(10, vec![Value::Compound(r)]));
        let o = offers_from_nbt(&c, &t);
        assert_eq!(o.len(), 1);
        assert_eq!((o[0].a.meta, o[0].a.count, o[0].uses, o[0].max_uses, o[0].demand, o[0].trader_exp, o[0].reward_exp), (0, 24, 3, 16, 5, 2, true));
        assert!(o[0].b.is_none());
    }

    #[test]
    fn tier_by_exp() {
        let mut s = TradeState::default();
        assert_eq!(s.tier(), 0);
        s.exp = 10;
        assert_eq!(s.tier(), 1);
        s.exp = 69;
        assert_eq!(s.tier(), 1);
        s.exp = 300;
        assert_eq!(s.tier(), 4);
    }

    fn offer(count: u8, mult: f32) -> Offer {
        let st = Stack { id: 1, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 };
        Offer { a: st.clone(), b: None, sell: st, uses: 0, max_uses: 16, tier: 0, trader_exp: 2, reward_exp: true, demand: 0, mult, mult_b: 0.0 }
    }

    #[test]
    fn prices() {
        // 需要: 24 枚 × 0.05 × 需要 4 = +4
        let mut o = offer(24, 0.05);
        assert_eq!(priced(&o, [0, 0], 0, 0).a.count, 24);
        o.demand = 4;
        assert_eq!(priced(&o, [0, 0], 0, 0).a.count, 28);
        // 需要が負なら上げない
        o.demand = -10;
        assert_eq!(priced(&o, [0, 0], 0, 0).a.count, 24);
        // 治した村人（-25・-20）: (25 + 100) × 0.05 = 6 下がる
        o.demand = 0;
        assert_eq!(priced(&o, [-25, -20], 0, 0).a.count, 18);
        // 村の英雄 1: floor(0.3 × 24) = 7 下がる
        assert_eq!(priced(&o, [0, 0], 1, 0).a.count, 17);
        // 評判: 良い評判 20 × 0.05 = 1 下がる。悪い評判では上がらない（統合版）
        assert_eq!(priced(&o, [0, 0], 0, 20).a.count, 23);
        assert_eq!(priced(&o, [0, 0], 0, -100).a.count, 24);
        // 1 より下にはしない
        let o = offer(1, 0.2);
        assert_eq!(priced(&o, [-25, -20], 5, 0).a.count, 1);
    }

    #[test]
    fn cure_prices_bds() {
        // BDS 1.26.70.3 で測った値段（倍率 0.05。羊毛 18・染料 12・粘土 10・石 20）
        let p = |n: u8, c: [i32; 2]| priced(&offer(n, 0.05), c, 0, 0).a.count;
        assert_eq!((p(18, [-25, -20]), p(12, [-25, -20]), p(3, [-25, -20])), (12, 6, 1));
        assert_eq!((p(10, [-25, 0]), p(20, [-25, 0])), (9, 19));
        // 上限: -300 でも -25 と同じ・-30 でも -20 と同じ
        assert_eq!(p(20, [-300, 0]), 19);
        assert_eq!((p(18, [0, -30]), p(12, [0, -30])), (13, 7));
        assert_eq!((p(18, [-10, -8]), p(12, [-10, -8]), p(2, [-10, -8])), (16, 10, 1));
    }

    #[test]
    fn restock_updates_demand() {
        let mut s = TradeState { offers: vec![offer(10, 0.05), offer(10, 0.05)], exp: 0, restocked: 0, need: vec![] };
        assert!(!s.restock());
        // 使い切った: +16 - 0。もう片方は売れていないので 0 のまま（マイナスにしない）
        s.offers[0].uses = 16;
        assert!(s.restock());
        assert_eq!((s.offers[0].demand, s.offers[0].uses, s.offers[1].demand), (16, 0, 0));
        // 1 つも売れなくても下がる（BDS 1.26.70.3: 48 → 32 → 16 → 0）
        s.offers[0].demand = 48;
        let got: Vec<i32> = (0..4).map(|_| (s.restock(), s.offers[0].demand).1).collect();
        assert_eq!(got, vec![32, 16, 0, 0]);
        // 前の KDS が残したマイナスは次の補充で 0
        s.offers[0].demand = -32;
        assert!(s.restock());
        assert_eq!(s.offers[0].demand, 0);
    }

    #[test]
    fn client_list_all_tiers_and_base_count() {
        // BDS 1.26.70.3: 段 0 の村人でも 4 段目まで全部送る。治した村人の粘土 10 → buyA 9・buyCountA 10。B が無ければ buyB なし
        let t = Tables::load(&crate::data::vanilla_items());
        let blocks = crate::data::Blocks::load();
        let mut st = TradeState { offers: vec![offer(10, 0.05), offer(20, 0.05)], exp: 0, restocked: 0, need: vec![] };
        st.offers[1].tier = 3;
        assert_eq!(st.view([-25, 0], 0, 0).len(), 1);
        let c = client_offers_nbt(&st, [-25, 0], 0, 0, &t, &blocks);
        let Some(Value::List(_, l)) = c.get("Recipes") else { panic!() };
        assert_eq!(l.len(), 2);
        let got: Vec<(i64, i64, i64, bool)> = l
            .iter()
            .map(|r| {
                let Value::Compound(r) = r else { panic!() };
                let Some(Value::Compound(a)) = r.get("buyA") else { panic!() };
                (a.int("Count").unwrap(), r.int("buyCountA").unwrap(), r.int("tier").unwrap(), r.get("buyB").is_some())
            })
            .collect();
        assert_eq!(got, vec![(9, 10, 0, false), (19, 20, 3, false)]);
        // 需要もそのまま送る（BDS: 需要 10 の粘土 10 → buyA 14・buyCountA 10・demand 10）
        st.offers[0].demand = 10;
        let c = client_offers_nbt(&st, [-25, 0], 0, 0, &t, &blocks);
        let Some(Value::List(_, l)) = c.get("Recipes") else { panic!() };
        let Value::Compound(r) = &l[0] else { panic!() };
        let Some(Value::Compound(a)) = r.get("buyA") else { panic!() };
        assert_eq!((a.int("Count"), r.int("buyCountA"), r.int("demand")), (Some(14), Some(10), Some(10)));
        // 保存は元の数のまま（buyB も書く）
        let s = offers_save_nbt(&st, &t, &blocks);
        let Some(Value::List(_, l)) = s.get("Recipes") else { panic!() };
        let Value::Compound(r) = &l[0] else { panic!() };
        assert_eq!((r.int("buyCountA"), r.get("buyB").is_some()), (Some(10), true));
    }

    #[test]
    fn parse_item_names() {
        let d = item_def(&serde_json::json!({"item": "minecraft:dye:4", "quantity": {"min": 2, "max": 3}}));
        assert_eq!((d.name.as_str(), d.meta, d.qty), ("minecraft:dye", 4, (2, 3)));
        let d = item_def(&serde_json::json!({"item": "minecraft:emerald", "quantity": 5}));
        assert_eq!((d.name.as_str(), d.meta, d.qty), ("minecraft:emerald", 0, (5, 5)));
    }

    #[test]
    fn cartographer_banners_by_mark() {
        // 地図製作者の 4 段目（frame と旗 14 種から 2 つ）。旗は村人の種類で選べる色が違う
        let t = Tables::load(&crate::data::vanilla_items());
        let table = crate::game::mobs::tables().trades.get("trading/economy_trades/cartographer_trades.json").expect("表");
        let banner = t.by_name("minecraft:banner").unwrap().id;
        // 平原（0）: 15・11・3・9、雪（4）: 4・15・1・6・12
        for (mark, ok) in [(0, vec![15u32, 11, 3, 9]), (4, vec![4, 15, 1, 6, 12])] {
            let mut seen = std::collections::HashSet::new();
            for seed in 0..60u64 {
                let mut rng = Rng::seeded(seed + 1);
                let mut cx = Ctx::new(&t);
                cx.mark = mark;
                let offers = generate(table, &mut cx, &mut rng);
                let tier3: Vec<&Offer> = offers.iter().filter(|o| o.tier == 3).collect();
                assert_eq!(tier3.len(), 2, "4 段目は 2 つ（種類 {mark}）");
                for o in tier3 {
                    if o.sell.id == banner {
                        assert!(ok.contains(&o.sell.meta), "種類 {mark} に旗 {}", o.sell.meta);
                        assert_eq!(t.name(o.a.id), "minecraft:emerald");
                        seen.insert(o.sell.meta);
                    }
                }
            }
            assert!(seen.len() >= 3, "種類 {mark} の旗の色 {seen:?}");
        }
    }
}

#[cfg(test)]
mod trade_names {
    use crate::game::items::Tables;

    fn walk(v: &serde_json::Value, out: &mut Vec<(String, u32)>) {
        match v {
            serde_json::Value::Object(o) => {
                if let Some(n) = o.get("item").and_then(|x| x.as_str()) {
                    // "minecraft:dye:4" のように値が付いていることがある
                    let parts: Vec<&str> = n.split(':').collect();
                    let (name, meta) = match parts.as_slice() {
                        [ns, id, m] if m.parse::<u32>().is_ok() => (format!("{ns}:{id}"), m.parse().unwrap()),
                        [id] => (format!("minecraft:{id}"), 0),
                        _ => (n.to_string(), 0),
                    };
                    let mut metas = vec![meta];
                    for f in o.get("functions").and_then(|x| x.as_array()).into_iter().flatten() {
                        if let (Some(a), Some(b)) = (f["data"]["min"].as_u64(), f["data"]["max"].as_u64()) {
                            metas = (a as u32..=b as u32).collect();
                        } else if let Some(d) = f["data"].as_u64() {
                            metas = vec![d as u32];
                        }
                    }
                    out.extend(metas.into_iter().map(|m| (name.clone(), m)));
                }
                o.values().for_each(|x| walk(x, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }

    /// バニラの取引の表の名前が、全部アイテム表にある（昔の名前は defs::modern_name が直す）
    #[test]
    fn trade_names_resolve() {
        let t = Tables::load(&crate::data::vanilla_items());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vanilla/1.26.66/bp/trading");
        let mut list = vec![];
        let mut dirs = vec![dir];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "json") {
                    list.push(p);
                }
            }
        }
        assert!(list.len() > 10, "表が見つからない: {}", list.len());
        let mut bad = std::collections::BTreeSet::new();
        let mut old = std::collections::BTreeSet::new();
        for f in list {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&f).unwrap_or_default()) else { continue };
            let mut names = vec![];
            walk(&v, &mut names);
            for (n, m) in names {
                let (nn, _) = super::super::defs::modern_name(&t, n.clone(), m);
                if t.by_name(&nn).is_none() {
                    bad.insert(format!("{n}:{m}"));
                }
                if t.by_name(&n).is_none() {
                    old.insert(n.clone());
                }
            }
        }
        println!("読み替えている昔の名前: {old:?}");
        assert!(bad.is_empty(), "アイテム表に無い名前: {bad:?}");
    }
}
