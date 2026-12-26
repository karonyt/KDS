//! アイテム・ブロックの性質と、レシピ・クリエイティブの一覧（data/vanilla/<版>/ から）。
//! - アイテムの番号: BDS の ItemRegistry
//! - 重ねられる数・耐久・道具・防具: dragonfly.json（tools/df-export）
//! - ブロックの硬さ・ドロップ・光・燃えやすさ: dragonfly.json
//! - レシピ: recipes.json（BDS の CraftingData を tools/capture-bds decode で）
//! - クリエイティブ: BDS の CreativeContent

use crate::proto::io::{Reader, Writer};
use crate::proto::nbt::{self, Compound, Enc, Value};
use std::collections::HashMap;

/// 1 つのアイテム（数・状態・NBT・通信の番号）。
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub id: i16,
    pub meta: u32,
    pub count: u8,
    /// ブロックのアイテムなら置くブロック（通信用ハッシュ）
    pub block_rid: u32,
    pub nbt: Option<Compound>,
    /// サーバーが付けた番号（ItemStackRequest で使う）
    pub stack_id: i32,
}

impl Stack {
    pub fn is_empty(&self) -> bool {
        self.id == 0 || self.count == 0
    }
    /// 数と番号以外が同じか（重ねられるか）。
    pub fn same_kind(&self, o: &Stack) -> bool {
        // block_rid 0 は「アイテムの既定のブロック」（BDS の保存・レシピ・落とし物で付かない）。BDS は名前と値で重ねる
        self.id == o.id && self.meta == o.meta && (self.block_rid == o.block_rid || self.block_rid == 0 || o.block_rid == 0) && nbt::same_item_nbt(&self.nbt, &o.nbt)
    }
    /// クライアントから見て同じ物か（数も見る）。クライアントへ送らない NBT（server_only_key）は比べない。
    /// 枠の番号を付け直すかどうかに使う（inventory.rs の set）: クライアントは届いた物が今の物と同じなら枠の番号を書き換えないので、
    /// クライアントに見えない所だけが違う物（アイテムの動的プロパティだけを書き換えた物）に新しい番号を付けると、サーバーだけ番号が進む
    pub fn same_to_client(&self, o: &Stack) -> bool {
        if self.count != o.count || self.id != o.id || self.meta != o.meta || !(self.block_rid == o.block_rid || self.block_rid == 0 || o.block_rid == 0) {
            return false;
        }
        let empty = Compound::new();
        nbt::same_compound_except(self.nbt.as_ref().unwrap_or(&empty), o.nbt.as_ref().unwrap_or(&empty), server_only_key)
    }
}

/// クライアントへ送らない（サーバーだけが持つ）アイテムの NBT のキー。write_extra はこれを落として送る:
/// karo_dp（アイテムの動的プロパティ）・BDS の品の DynamicProperties と合わせたときに残した元の値（item_dp.rs）・
/// バンドルの中身と重さ（窓 125 で送る。bundle.rs）
pub fn server_only_key(k: &str) -> bool {
    k == "karo_dp" || k == super::item_dp::BDS_KEY || k == super::item_dp::SHADOW_KEY || k == super::bundle::CONTENT || k == super::bundle::WEIGHT
}

/// 入れ子の品（シュルカーボックスの tag.Items[].tag など）からも、サーバーだけの NBT を落とす。
/// 12/19 Earth #0116: 白いシュルカーボックスにバックパック 24 個（中身は各 karo_dp）を入れた人の品が 1.8 MB になり、
/// 上の段の karo_dp しか落としていなかったため丸ごと送っていた。その人は入る途中（ワールドを生成中）で止まり続けた。
pub fn strip_server_only(v: &Value) -> Value {
    match v {
        Value::Compound(c) => Value::Compound(Compound(
            c.0.iter().filter(|(k, _)| !server_only_key(k)).map(|(k, v)| (k.clone(), strip_server_only(v))).collect(),
        )),
        Value::List(t, l) if *t == 10 => Value::List(*t, l.iter().map(strip_server_only).collect()),
        _ => v.clone(),
    }
}

/// ブロックエンティティ（チェスト・樽・シュルカーボックスなどの Items）をクライアントへ送るときに、入っている品の
/// 動的プロパティ（karo_dp・BDS の DynamicProperties・合わせたときの元の値）を落とす。品のパケット（write_extra）と同じ決まり。
/// 12/21 Earth: 地形（SubChunk）とブロックの更新（BlockActorData）では落としておらず、バックパックの入った箱のあるチャンクは
/// 1 つの SubChunk が 0.6 MB を超え、受け取ったクライアントが数秒固まっていた（BDS も箱の Items は送るが、品の動的プロパティは送らない）。
/// バンドルの中身は残す（箱の中の品の見た目に要るかもしれないので、BDS と比べるまで変えない）。
pub fn strip_dp_for_client(v: &Value) -> Value {
    fn dp_key(k: &str) -> bool {
        k == "karo_dp" || k == super::item_dp::BDS_KEY || k == super::item_dp::SHADOW_KEY
    }
    match v {
        Value::Compound(c) => Value::Compound(Compound(c.0.iter().filter(|(k, _)| !dp_key(k)).map(|(k, v)| (k.clone(), strip_dp_for_client(v))).collect())),
        Value::List(t, l) if *t == 10 => Value::List(*t, l.iter().map(strip_dp_for_client).collect()),
        _ => v.clone(),
    }
}

/// ItemInstance・Item の後ろにつく「付け足し」（NBT など）を読む。
pub fn parse_extra(b: &[u8]) -> Option<Compound> {
    let mut r = Reader::new(b);
    let len = r.i16().ok()?;
    if len == -1 {
        let _ver = r.u8().ok()?;
        nbt::read_compound(&mut r, Enc::LittleEndian).ok().filter(|c| !c.0.is_empty())
    } else {
        None
    }
}

pub fn write_extra(w: &mut Writer, nbt: &Option<Compound>, shield: bool) {
    let mut e = Writer::new();
    // CanPlaceOn・CanDestroy（/give の components）は NBT ではなく専用の欄で送る
    let list = |k: &str| -> Vec<String> {
        match nbt.as_ref().and_then(|n| n.get(k)) {
            Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::String(s) = v { Some(s.clone()) } else { None }).collect(),
            _ => vec![],
        }
    };
    let (place_on, destroy) = (list("CanPlaceOn"), list("CanDestroy"));
    // バンドルの中身と重さは送らない（窓 125 で送る。bundle.rs）
    let rest = nbt.as_ref().map(|n| {
        // karo_dp（アイテムの動的プロパティ）はサーバーだけの物で、BDS も送らない。12/13 資源4: Earth から来た 5 万字を超える
        // karo_dp を送っていて、YUU 137509 が入る途中で固まった（PC・サーバー移動）
        // BDS の品の DynamicProperties（取り込んだまま移っていない物）と、合わせたときに残した元の値（item_dp.rs）も同じく送らない
        Compound(
            n.0.iter()
                .filter(|(k, _)| k != "CanPlaceOn" && k != "CanDestroy" && !server_only_key(k))
                .map(|(k, v)| (k.clone(), strip_server_only(v)))
                .collect(),
        )
    });
    match &rest {
        Some(n) if !n.0.is_empty() => {
            e.i16(-1).u8(1);
            nbt::write_root(&mut e, Enc::LittleEndian, "", &Value::Compound(n.clone()));
        }
        _ => {
            e.i16(0);
        }
    }
    for l in [&place_on, &destroy] {
        e.u32(l.len() as u32);
        for s in l {
            e.i16(s.len() as i16).bytes(s.as_bytes());
        }
    }
    if shield {
        e.i64(0);
    }
    w.byte_slice(&e.into_inner());
}

#[derive(Clone, Debug, Default)]
pub struct ItemInfo {
    pub name: String,
    pub id: i16,
    pub max_count: u8,
    /// -1 なら耐久なし
    pub durability: i32,
    /// 道具の種類（pickaxe・axe・shovel・hoe・shears・sword）と段（1 木〜4 ダイヤ）
    pub tool: Option<(String, u8)>,
    pub attack: i32,
    /// 防具の場所（head・chest・legs・feet）と防御
    pub armour: Option<String>,
    pub defence: f32,
}

#[derive(Clone, Debug, Default)]
pub struct BlockProps {
    /// 雪の層の height（0〜7）。モブの当たりだけ箱が 1 段低い（mobs/physics.rs の walk_boxes）
    pub snow: Option<u8>,
    /// -1 なら壊せない
    pub hardness: f32,
    pub blast: f32,
    pub light: u8,
    /// None ならふつうの不透明ブロック
    pub diffuse: Option<u8>,
    pub flame: Option<[i32; 3]>,
    pub replaceable: bool,
    /// 道具 → 掘れる最低の段（0 = 素手・どれでも）
    pub harvest: Vec<(String, u8)>,
    pub effective: Vec<String>,
    /// ふつう・シルクタッチ・ハサミ のドロップ（drop_table の番号）
    pub drops: [Option<usize>; 3],
    pub xp: [i32; 2],
    /// 独自ブロックの道具ごとの速さ（addon_blocks.rs の item_specific_speeds。players.rs の break_ticks）
    pub item_speeds: Vec<(String, f32)>,
    /// 当たり判定の箱（0〜1 の座標, minX minY minZ maxX maxY maxZ）
    pub boxes: Vec<[f32; 6]>,
    /// 投げた物・矢・見通し・爆発の陰が当たる箱（boxes と違う物だけ。Tables::clip_boxes・Terrain::clip）。
    /// 柵・塀・フェンスゲートは、体の当たりが 1.5 の高さで、投げた物の当たりは見た目の高さ（1。BDS 1.26.70.3 12/24 bp/KaroFn1: 柵の横木に
    /// 真上から落とした矢は 1.0 で刺さり、1.25 の高さを横に飛ばした雪玉・矢・ポーション・ウィンドチャージは柵も塀も越える。石の落とし物は 1.5 で止まる）
    pub clip: Option<Vec<[f32; 6]>>,
    /// 面が固いか（下・上・北・南・西・東）
    pub solid: [bool; 6],
}

/// ドロップの 1 つの結果（アイテム, meta, 数）と割合。
pub type Outcome = (Vec<(String, u32, u8)>, f32);

/// 落とす物の表が BDS と違うブロックの決まり（BDS 1.26.70.3 に全ブロックを destroy させて比べた。12/10 tools/use-cmp/drops.py）
#[derive(Clone, Copy, Debug, PartialEq)]
enum DropFix {
    /// 何も落とさない（強化された深層岩・実の無いスイートベリーの低木）
    Nothing,
    // ---- ここから BDS 1.26.70.3 の実測（12/22 par-loot。模擬プレイヤーで壊した結果と LootTableManager の答えが一致した。1 つ 4000 回）
    /// 葉（苗・リンゴも出るか）。苗 5%・6.25%・8.33%・10%、棒 2%・2.5%・3.33%・10%、リンゴ 0.5%・0.56%・0.63%・0.83%（幸運 0〜3）を別々に引く。1 つずつ
    Leaves(Option<&'static str>, bool),
    /// 草・シダ: ハサミでそのもの（名前・数）、ほかは幸運・シルクタッチによらず 12.5% で小麦の種 1 つ
    Grass(&'static str, u8),
    /// 枯れ木: ハサミでそのもの、ほかは（シルクタッチでも）棒 0〜2
    DeadBush,
    /// 最小〜最大の乱数の数（名前・最小・最大・幸運の段だけ 0〜L を足すか・シルクタッチでも同じか）
    Range(&'static str, u8, u8, bool, bool),
    /// 育ちきった小麦・ビートルート: 実（最大数）と、種を（3＋幸運）回 8/15 で 1 つずつ
    Grain(&'static str, u8, &'static str),
    /// 育ちきったニンジン・ジャガイモ: 1＋（3＋2×幸運）回 8/15。ジャガイモは毒のジャガイモが別に 2%
    Root(&'static str, bool),
    /// きらめくブラックストーン: 10%・14.3%・25%・100% で金塊 2〜5
    Gilded,
    /// 積もった雪の段（height 0〜7）: 雪玉 1・1・1・2・2・3・3・4、シルクタッチは段の数だけの雪（8 段は雪ブロック）
    SnowLayer(u8),
    /// コーラスの茎: 何で壊しても 50% で実 1 つ
    HalfChorus,
    /// 決まった物いくつか（シルクタッチでも同じ）
    List(&'static [(&'static str, u8)]),
    /// シルクタッチで決まった数（名前・数）。素手は表のまま
    SilkN(&'static str, u8),
    /// シルクタッチでも素手と同じ物（壁の看板・リピーター・点いたランプなど。前は中のブロックが物になって落ちた）
    SilkSame,
    /// アメジストの塊: ツルハシで 4・ほかは 2
    Amethyst,
    /// キノコブロック: 0〜2 個（−6〜2 の乱数を 0 で切る）
    Mushroom(&'static str),
    /// メロン・カボチャの茎: 3 回、(growth+1)/15 の確率で種 1 つ
    Stem(&'static str, u8),
    /// ツイスティングバイン・ウィーピングバイン: 33%・55%・77%・100%（幸運 0〜3）。シルクタッチは必ず
    Vines,
    /// クモの巣: 剣で糸・ハサミで巣・ほかは無し
    Web,
    /// 育ちきっていないピッチャー植物: さや 1 つ
    PitcherPod,
    /// ハサミと シルクタッチ で数が決まっている物（名前・ハサミの数・シルクの数）。素手は表のまま
    Plant(&'static str, u8, u8),
    /// シルクタッチで別の物を落とす（感染した石は石・スカルク系・アメジストの芽は自分自身。素手は表のまま）
    SilkAs(&'static str),
    /// どの道具でも決まった物・数（シルクタッチを除く: シルクは表のまま）。ヒカリゴケ状のレジン塊は面の数・クリーキングハートはレジン塊 3
    Always(&'static str, u8, bool),
    /// 雪のブロック: シャベル以外では何も落ちない（BDS 1.26.70.3: 素手で何も）
    NeedShovel,
    /// 化石化したオークのハーフブロック 2 枚重ね: オークのハーフブロック 2 つ
    TwoOakSlabs,
}

/// 幸運（fortune）の増え方（minecraft.wiki の Fortune・Java の loot table の apply_bonus と同じ式）
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fortune {
    /// 鉱石: 2/(L+2) で 1 倍、残りは 2〜L+1 倍が同じ割合（ore_drops）
    Ore,
    /// 0〜L 個を足す（上限つき。0 = 上限なし）（uniform_bonus_count）
    Uniform(u8),
    /// 砂利: 火打石の出る割合 10%・14%・25%・100%
    Gravel,
}

#[derive(Clone, Debug)]
pub enum Descriptor {
    Any,
    Item { name: String, meta: Option<u32> },
    Tag(String),
    Other,
}

#[derive(Clone, Debug)]
pub struct Recipe {
    pub id: String,
    pub block: String,
    pub inputs: Vec<(Descriptor, u32)>,
    pub outputs: Vec<Stack>,
    /// 形のあるレシピの幅・高さ
    pub shape: Option<(u32, u32)>,
}

pub struct Tables {
    pub items: Vec<ItemInfo>,
    by_id: HashMap<i16, usize>,
    by_name: HashMap<String, usize>,
    pub blocks: crate::game::redstone::kind::Map<u32, BlockProps>,
    pub drop_table: Vec<Vec<Outcome>>,
    /// 落とす物の表（dragonfly）が BDS と違うブロックの直し（ブロックの番号 → 決まり）
    drop_fix: HashMap<u32, DropFix>,
    /// 2 マスの物の上の半分（道具を問わない壊れ方では落とさず、残った下の半分が崩れて 1 つ落とす）
    upper_half: std::collections::HashSet<u32>,
    /// 幸運（fortune）で増えるブロック（ブロックの番号 → 増え方）
    fortune: HashMap<u32, Fortune>,
    pub recipes: HashMap<u32, Recipe>,
    /// 中身を引き継ぐレシピの番号（BDS の user_data_shapeless: シュルカーボックス・バンドルの染め直し。craft_special.rs）
    pub user_data_recipes: std::collections::HashSet<u32>,
    /// 作業台で作った物に付いている中の情報（(番号, meta) → 花火の Fireworks・花火の星の FireworksItem と customColor・旗の Type）。`fill_made`
    made_nbt: HashMap<(i16, u32), Compound>,
    /// クリエイティブの番号 → アイテム
    pub creative: HashMap<u32, Stack>,
    pub shield_id: i16,
    /// (アイテム, meta) → 置くブロック
    item_blocks: HashMap<(i16, u32), u32>,
    /// 作業台として開く独自ブロック（名前）
    pub workbenches: std::collections::HashSet<String>,
    /// アドオンの食べ物（minecraft:food）: 番号 → (満腹度, 隠し満腹度の倍率, いつでも食べられる, 食べたあとに残る物, 食べる tick)。
    /// food.rs の Foods::load が食べ物の表へ足す（12/11 まで読み捨てていて、アドオンの料理を食べてもサーバー側の満腹度が増えなかった）
    pub addon_foods: HashMap<i16, (i32, f32, bool, Option<String>, u32)>,
    /// パックが新しい形式（1.16.100 以上）で定義し直したバニラの物。BDS ではバニラの動き（バンドルの入れ物・投げる・
    /// クールダウン・食べ物など）が無くなり、定義に書いた部品だけになる（12/11 BDS 1.26.70.3 で karoearth パックのバンドル 17 種・ウィンドチャージを測った）
    pub replaced: std::collections::HashSet<i16>,
    /// 醸造のレシピ（CraftingData の potion: 入れる瓶の番号・meta、材料の番号・meta → できる瓶の番号・meta）
    pub brewing: Vec<Brew>,
    /// 瓶の種類を変える醸造（potion_container: 瓶の番号・材料の番号 → できる瓶の番号。meta はそのまま）
    pub brewing_containers: Vec<(i16, i16, i16)>,
    /// 行動パックのかまどのレシピ（材料の名前 → 焼き方。バニラの表より先に見る。addon_recipes.rs）
    pub smelt_pack: HashMap<String, Vec<Smelt>>,
    /// 行動パックが同じ identifier で上書きしたバニラのレシピ（minecraft:furnace_beef など。かまどの表で外す）
    pub recipe_replaced: std::collections::HashSet<String>,
    /// バンドルの番号（bundle::is_bundle を毎 tick 全員の持ち物で引くので、初めて引いたときに作る）
    pub bundle_ids: std::sync::OnceLock<std::collections::HashSet<i16>>,
}

/// かまど・燻製器・溶鉱炉の焼き方 1 つ（in_meta -1 は何でも）
#[derive(Clone, Debug)]
pub struct Smelt {
    pub id: String,
    pub in_meta: i32,
    pub out: String,
    pub out_meta: u32,
    pub count: u8,
    pub tags: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Brew {
    pub input: (i16, u32),
    pub reagent: (i16, u32),
    pub output: (i16, u32),
}

/// 面の固さ（下・上・北・南・西・東）を dragonfly の表から直す物。
/// - 階段: 表は weirdo_direction 0〜2 の向きがずれ、角（minecraft:corner）の面も崩れていた。
///   BDS 1.26.70.3 で測った（tools/use-cmp/torchsup.py。setblock の既定 weirdo 0 は東の面が固い）: 0 東・1 西・2 南・3 北が高い側（背の面）。
///   none は背の面だけ、inner_left は背と時計回りの隣、inner_right は背と反時計回りの隣、outer は横の面なし。上下は upside_down_bit。
/// - 棚（*_shelf）: 表に固い面が無かった。BDS は背の面（cardinal_direction の反対）だけ固い（既定 south → 北の面。上は固くない）。
/// - 開いたトラップドア: 表は固い面の向きが板の位置とずれていた（鉄は固い面なし）。板の寄っている側だけ固い（#1573）。
fn fix_solid(name: &str, states: &Compound) -> Option<[bool; 6]> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    // 面の番号: 2 北・3 南・4 西・5 東。時計回り: 北→東→南→西
    let cw = |f: usize| match f {
        2 => 5,
        5 => 3,
        3 => 4,
        _ => 2,
    };
    let ccw = |f: usize| match f {
        2 => 4,
        4 => 3,
        3 => 5,
        _ => 2,
    };
    if short.ends_with("_stairs") {
        let w = match states.get("weirdo_direction")? {
            Value::Int(v) => *v,
            _ => return None,
        };
        let ud = matches!(states.get("upside_down_bit"), Some(Value::Byte(1)));
        let corner = match states.get("minecraft:corner") {
            Some(Value::String(v)) => v.as_str(),
            _ => "none",
        };
        let back = match w {
            0 => 5,
            1 => 4,
            2 => 3,
            _ => 2,
        };
        let mut a = [false; 6];
        a[if ud { 1 } else { 0 }] = true;
        match corner {
            "inner_left" => {
                a[back] = true;
                a[cw(back)] = true;
            }
            "inner_right" => {
                a[back] = true;
                a[ccw(back)] = true;
            }
            "outer_left" | "outer_right" => {}
            _ => a[back] = true,
        }
        return Some(a);
    }
    // 開いたトラップドア: 板が寄っている側の面だけが固い（#1573 12/19）。
    // 表（dragonfly）は当たりの箱と固い面の向きが食い違っていた（direction 0 の箱は西の縁なのに東の面・1 は南・3 は西が固い。
    // 鉄のトラップドアは固い面なし）。そのため Earth 632,81,-5405 で、西寄りに開いた（direction 0）トラップドアの東隣の柵が
    // 西へつながり、腕が何段も出た。
    // direction は 0 西・1 東・2 北・3 南の縁（minecraft.wiki Trapdoor の Bedrock の block states）。
    // BDS 1.26.70.3 で測った（tools/use-cmp/fence1573）: 柵は、開いた板が自分の側に寄っているトラップドア（木・鉄とも）にだけつながる。
    // 閉じたトラップドア（上下とも）・離れた側に寄った板・ドア（開き閉め・4 向き）にはつながらない。閉じたものは表のまま
    if short.ends_with("trapdoor") && matches!(states.get("open_bit"), Some(Value::Byte(1))) {
        let face = match states.get("direction")? {
            Value::Int(0) => 4,
            Value::Int(1) => 5,
            Value::Int(2) => 2,
            Value::Int(3) => 3,
            _ => return None,
        };
        let mut a = [false; 6];
        a[face] = true;
        return Some(a);
    }
    if short.ends_with("_shelf") {
        let back = match states.get("minecraft:cardinal_direction") {
            Some(Value::String(v)) => match v.as_str() {
                "north" => 3,
                "south" => 2,
                "west" => 5,
                _ => 4,
            },
            _ => return None,
        };
        let mut a = [false; 6];
        a[back] = true;
        return Some(a);
    }
    None
}

#[cfg(test)]
mod fix_solid_tests {
    use super::*;

    fn st(w: i32, ud: i8, corner: &str) -> Compound {
        let mut c = Compound::new();
        c.insert("weirdo_direction".to_string(), Value::Int(w));
        c.insert("upside_down_bit".to_string(), Value::Byte(ud));
        c.insert("minecraft:corner".to_string(), Value::String(corner.into()));
        c
    }

    #[test]
    fn stairs_and_shelf() {
        // BDS 1.26.70.3: setblock の既定の階段は東の面と下の面が固い
        assert_eq!(fix_solid("minecraft:oak_stairs", &st(0, 0, "none")), Some([true, false, false, false, false, true]));
        assert_eq!(fix_solid("minecraft:oak_stairs", &st(3, 1, "none")), Some([false, true, true, false, false, false]));
        assert_eq!(fix_solid("minecraft:oak_stairs", &st(3, 0, "inner_left")), Some([true, false, true, false, false, true]));
        assert_eq!(fix_solid("minecraft:oak_stairs", &st(2, 0, "outer_right")), Some([true, false, false, false, false, false]));
        let mut c = Compound::new();
        c.insert("minecraft:cardinal_direction".to_string(), Value::String("south".into()));
        assert_eq!(fix_solid("minecraft:oak_shelf", &c), Some([false, false, true, false, false, false]));
        assert_eq!(fix_solid("minecraft:stone", &Compound::new()), None);
    }

    #[test]
    fn open_trapdoor_panel_side() {
        // #1573: direction 0 西・1 東・2 北・3 南の縁に板が寄る（BDS 1.26.70.3 でその面に柵がつながる）
        let td = |d: i32, open: i8| {
            let mut c = Compound::new();
            c.insert("direction".to_string(), Value::Int(d));
            c.insert("open_bit".to_string(), Value::Byte(open));
            c.insert("upside_down_bit".to_string(), Value::Byte(0));
            c
        };
        assert_eq!(fix_solid("minecraft:spruce_trapdoor", &td(0, 1)), Some([false, false, false, false, true, false]));
        assert_eq!(fix_solid("minecraft:spruce_trapdoor", &td(1, 1)), Some([false, false, false, false, false, true]));
        assert_eq!(fix_solid("minecraft:iron_trapdoor", &td(2, 1)), Some([false, false, true, false, false, false]));
        assert_eq!(fix_solid("minecraft:trapdoor", &td(3, 1)), Some([false, false, false, true, false, false]));
        // 閉じたものは表のまま
        assert_eq!(fix_solid("minecraft:spruce_trapdoor", &td(0, 0)), None);
    }
}

/// レシピの出来上がりに付く中の情報（recipes.json の NBTData）。型は BDS の CraftingData のとおり:
/// 色の並び（FireworkColor・FireworkFade）は ByteArray、旗の Type と customColor は Int、ほかの数は Byte、空の Explosions は型 0 のリスト
fn recipe_nbt(v: &serde_json::Value) -> Option<Compound> {
    use serde_json::Value as J;
    let o = v.as_object().filter(|o| !o.is_empty())?;
    let mut c = Compound::new();
    for (k, v) in o {
        let x = match v {
            J::Object(_) => Value::Compound(recipe_nbt(v).unwrap_or_default()),
            J::Array(a) if k == "FireworkColor" || k == "FireworkFade" => Value::ByteArray(a.iter().map(|x| x.as_i64().unwrap_or(0) as u8).collect()),
            J::Array(a) => Value::List(if a.is_empty() { 0 } else { 10 }, a.iter().filter_map(recipe_nbt).map(Value::Compound).collect()),
            J::String(s) => Value::String(s.clone()),
            v if k == "Type" || k == "customColor" => Value::Int(v.as_i64().unwrap_or(0) as i32),
            v => Value::Byte(v.as_i64().unwrap_or(0) as i8),
        };
        c.insert(k.clone(), x);
    }
    Some(c)
}

fn states_from_json(v: &serde_json::Value) -> Compound {
    let mut c = Compound::new();
    for s in v.as_array().into_iter().flatten() {
        let k = s["k"].as_str().unwrap_or("").to_string();
        let val = match s["t"].as_str() {
            Some("byte") => Value::Byte(s["v"].as_i64().unwrap_or(0) as i8),
            Some("int") => Value::Int(s["v"].as_i64().unwrap_or(0) as i32),
            _ => Value::String(s["v"].as_str().unwrap_or("").to_string()),
        };
        c.insert(k, val);
    }
    c
}

impl Tables {
    pub fn load(registry: &[crate::proto::packets::ItemEntry]) -> Self {
        Self::load_with(registry, &crate::data::vanilla().bds[&145], &HashMap::new())
    }

    /// 行動パックがあるとき: クリエイティブの一覧と、番号が変わったバニラのアイテム（前 → 後）を渡す（addon.rs）
    pub fn load_with(registry: &[crate::proto::packets::ItemEntry], creative: &[u8], remap: &HashMap<i16, i16>) -> Self {
        let v = crate::data::vanilla();
        let df: serde_json::Value = serde_json::from_slice(&v.dragonfly).expect("dragonfly.json");
        // dragonfly のアイテム（名前と meta 0）
        let mut df_items: HashMap<&str, &serde_json::Value> = HashMap::new();
        for it in df["items"].as_array().into_iter().flatten() {
            if it["meta"].as_i64().unwrap_or(0) == 0 {
                df_items.insert(it["name"].as_str().unwrap_or(""), it);
            }
        }
        let mut items = vec![];
        let mut by_id = HashMap::new();
        let mut by_name = HashMap::new();
        for e in registry {
            let d = df_items.get(e.name.as_str());
            // コンポーネントのアイテムは max_stack_size を見る
            let comp_max = e
                .data
                .compound("components")
                .and_then(|c| c.compound("item_properties"))
                .and_then(|p| p.int("max_stack_size"));
            let max_count = d.and_then(|d| d["max_count"].as_u64()).map(|x| x as i64).or(comp_max).unwrap_or(64).clamp(1, 64) as u8;
            let info = ItemInfo {
                name: e.name.clone(),
                id: e.runtime_id,
                max_count,
                // dragonfly に無い物は BDS の値（トライデント・盾・釣り竿など）
                durability: d.and_then(|d| d["durability"].as_i64()).filter(|&x| x > 0).unwrap_or(match e.name.as_str() {
                    "minecraft:trident" => 251,
                    "minecraft:mace" => 501,
                    // 槍（1.26.x）: 同じ素材の剣と同じ（測っていない。素材の表から）
                    // （12/11 BDS 1.26.70.3 のスクリプトの maxDurability: 木 60・石 130・銅 190・鉄 250・金 30・ダイヤ 1560・ネザライト 2030。
                    //   ここの数は「減りがこの数になったら壊れる」なので +1。金は 32 だったので、減り 31 の槍を BDS の鯖へ持っていくと読み込めなかった）
                    "minecraft:wooden_spear" => 61,
                    "minecraft:stone_spear" => 131,
                    "minecraft:copper_spear" => 191,
                    "minecraft:iron_spear" => 251,
                    "minecraft:golden_spear" => 31,
                    "minecraft:diamond_spear" => 1561,
                    "minecraft:netherite_spear" => 2031,
                    "minecraft:shield" => 337,
                    "minecraft:fishing_rod" => 385,
                    "minecraft:carrot_on_a_stick" => 26,
                    "minecraft:warped_fungus_on_a_stick" => 101,
                    "minecraft:brush" => 65,
                    "minecraft:wolf_armor" => 65,
                    _ => -1,
                }) as i32,
                tool: d.and_then(|d| Some((d["tool"].as_str()?.to_string(), d["tier"].as_u64().unwrap_or(0) as u8))),
                // dragonfly に無い物は BDS 1.26.66 で殴って測った値 − 1（トライデント 9・メイス 6。12/8 gt-join cmb）
                attack: d.and_then(|d| d["attack"].as_i64()).unwrap_or(match e.name.as_str() {
                    "minecraft:trident" => 8,
                    "minecraft:mace" => 5,
                    // 槍で突く（BDS 1.26.70.3 でラクダを殴った値 − 1。12/10 tools/use-cmp/hit.py）
                    "minecraft:wooden_spear" | "minecraft:golden_spear" => 1,
                    "minecraft:stone_spear" | "minecraft:copper_spear" => 2,
                    "minecraft:iron_spear" => 3,
                    "minecraft:diamond_spear" => 4,
                    "minecraft:netherite_spear" => 5,
                    _ => 0,
                }) as i32,
                // カメの甲羅は dragonfly の表に防具として無い（頭・防御 2。スクリプトの setEquipment(Head) が入らず、エンチャントも付かなかった）
                armour: d.and_then(|d| d["armour"].as_str().map(|s| s.to_string())).or_else(|| (e.name == "minecraft:turtle_helmet").then(|| "head".to_string())),
                defence: d.and_then(|d| d["defence"].as_f64()).unwrap_or(if e.name == "minecraft:turtle_helmet" { 2.0 } else { 0.0 }) as f32,
            };
            // 耐久のある物は重ならない（トライデント・メイス・槍などは表に無く、64 まで重なっていた）
            let mut info = info;
            if info.durability > 0 {
                info.max_count = 1;
            }
            by_id.insert(info.id, items.len());
            by_name.insert(info.name.clone(), items.len());
            items.push(info);
        }
        let shield_id = by_name.get("minecraft:shield").map(|&i| items[i].id).unwrap_or(i16::MIN);
        // ブロック
        let mut blocks = HashMap::new();
        for b in df["blocks"].as_array().into_iter().flatten() {
            let name = b["name"].as_str().unwrap_or("");
            let states = states_from_json(&b["states"]);
            let hash = crate::data::network_block_hash(name, &states);
            let drops = |k: &str| b["drops"][k].as_u64().map(|x| x as usize);
            let (harvest_fix, xp_fix) = props_fix(name.trim_start_matches("minecraft:"));
            let p = BlockProps {
                snow: None,
                hardness: b["hardness"].as_f64().unwrap_or(-1.0) as f32,
                blast: b["blast"].as_f64().unwrap_or(0.0) as f32,
                light: b["light"].as_u64().unwrap_or(0) as u8,
                diffuse: b["diffuse"].as_u64().map(|x| x as u8),
                flame: b["flame"].as_array().map(|a| [a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32, a[2].as_i64().unwrap_or(0) as i32]),
                // 表（dragonfly）に印が無いが、統合版で上に置くと置き換わる物（12/12 資源4: 落ち葉の上に置くと、画面では落ち葉が
                // 置いた物に変わり、サーバーは上に置いていた）
                replaceable: b["replaceable"].as_bool().unwrap_or(false)
                    || matches!(
                        b["name"].as_str().unwrap_or(""),
                        "minecraft:leaf_litter" | "minecraft:short_dry_grass" | "minecraft:tall_dry_grass" | "minecraft:bush" | "minecraft:seagrass" | "minecraft:glow_lichen" | "minecraft:sculk_vein" | "minecraft:resin_clump" | "minecraft:crimson_roots" | "minecraft:warped_roots"
                    ),
                harvest: b["harvest"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0) as u8)).collect()).unwrap_or_default(),
                effective: b["effective"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                drops: [drops("hand"), drops("silk"), drops("shears")],
                xp: [b["xp"][0].as_i64().unwrap_or(0) as i32, b["xp"][1].as_i64().unwrap_or(0) as i32],
                item_speeds: vec![],
                boxes: b["boxes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|x| {
                        let mut a = [0f32; 6];
                        for (i, v) in a.iter_mut().enumerate() {
                            *v = x[i].as_f64().unwrap_or(0.0) as f32;
                        }
                        a
                    })
                    .chain(arm_boxes(b))
                    // 泥・ソウルサンドの当たりは 14/16（表 dragonfly は丸ごと。BDS 1.26.70.3: 泥・ソウルサンドの上の落とし物は真ん中が
                    // +1.0 で止まり、下のホッパーに吸われる。丸ごとのままだと +1.125 で止まり、泥越しのホッパーが動かなかった 12/14）
                    .map(|mut a| {
                        if matches!(b["name"].as_str(), Some("minecraft:mud" | "minecraft:soul_sand")) && a == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0] {
                            a[4] = 0.875;
                        }
                        a
                    })
                    .collect(),
                clip: None,
                solid: {
                    let mut a = [false; 6];
                    for (i, v) in a.iter_mut().enumerate() {
                        *v = b["solid"][i].as_bool().unwrap_or(false);
                    }
                    fix_solid(name, &states).unwrap_or(a)
                },
            };
            // シュルカーボックスは表（dragonfly）に当たりの箱が無く、投げた物・落ちた物がすり抜けていた（12/17 運営）。閉じた箱は丸ごと 1 マス
            let mut p = p;
            if let Some((tool, lv)) = harvest_fix {
                p.harvest = std::iter::once((tool.to_string(), lv)).collect();
                // 泥レンガは「速く掘れる道具」も表に無い（BDS: 木のつるはしで 24 tick・素手 151 tick）
                if tool != "hand" && !p.effective.iter().any(|e| e == tool) {
                    p.effective.push(tool.to_string());
                }
            }
            if let Some(x) = xp_fix {
                p.xp = x;
            }
            if p.boxes.is_empty() && name.ends_with("shulker_box") {
                p.boxes = vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
            }
            // 塀（wall_box）・柵・フェンスゲート: 体の当たりは 1.5、投げた物の当たりは見た目の高さ
            if states.get("wall_post_bit").is_some() {
                let (b, top) = wall_box(&states);
                p.boxes = vec![b];
                p.clip = Some(vec![[b[0], b[1], b[2], b[3], top, b[5]]]);
            } else if name.ends_with("fence_gate") {
                // 閉じたゲートは 1.5 のまま: 横からの矢には当たり、マスの上の面から入る矢は抜ける（mobs/thrown.rs の over。
                // BDS 1.26.70.3 12/24 bp/KaroAr1: 真上から落とした矢は、向き・塀の中かどうかに関係なく 45 本とも下まで落ちた）
            } else if p.boxes.iter().any(|b| b[4] > 1.0) {
                p.clip = Some(p.boxes.iter().map(|b| [b[0], b[1], b[2], b[3], b[4].min(1.0), b[5]]).collect());
            }
            // 表（dragonfly）と BDS 1.26.70.3 の当たりが違う物（12/17。平らなワールドでブロックの真上と端から石を落とし、止まった高さを測った）
            match name {
                // 足場: 表は空。BDS は真ん中・端とも 1.0 で止まる（上の板。Java の足場の上に立つときの当たりと同じ形）
                "minecraft:scaffolding" if p.boxes.is_empty() => p.boxes = vec![[0.0, 0.875, 0.0, 1.0, 1.0, 1.0]],
                // 雪の層: 表は Java と同じ (height)×0.125（1 層目は空）。BDS は見た目どおり (height+1)×0.125（0 で 0.125・1 で 0.25・7 で 1.0）。
                // これは落ちた物・矢の当たり。モブ・乗り物・TNT は height×0.125（mobs/physics.rs の walk_boxes。BDS 1.26.70.3 12/23・bp/KaroSmD）
                "minecraft:snow_layer" => {
                    if let Some(Value::Int(h)) = states.get("height") {
                        p.snow = Some((*h).clamp(0, 7) as u8);
                        p.boxes = vec![[0.0, 0.0, 0.0, 1.0, (*h + 1) as f32 * 0.125, 1.0]];
                    }
                }
                // 空のコンポスターの底: 表は 0.1875（1 段目と同じ）。BDS は 0.125（1 段目 0.1875・満杯 0.9375 は表と同じ）
                "minecraft:composter" if matches!(states.get("composter_fill_level"), Some(Value::Int(0))) => {
                    for b in p.boxes.iter_mut() {
                        if b[0] > 0.0 && b[4] > 0.18 && b[4] < 0.19 {
                            b[4] = 0.125;
                        }
                    }
                }
                // 泡の柱: 表（dragonfly）は丸ごとの箱・全面固い。中身は水（2 層目も水）で、モブ・投げた物・落ちた物は中へ入る。
                // 丸ごとの箱のままだと、モブの当たりでは壁・天井になり、水流で運ばれたゾンビピグリンが泡の柱の手前（-3223.3）で止まり、
                // 柱の中のモブも持ち上がらなかった（12/18 #1566 資源2 2501,-3219 のピグリントラップ。BDS 1.26.70.3 では柱に入って天井まで上がる）
                "minecraft:bubble_column" => {
                    p.boxes.clear();
                    p.solid = [false; 6];
                }
                // ここから下は、全ブロックの全状態へ石を 9 点から落として見比べた分（BDS 1.26.70.3 12/24・bp/KaroSh1。表と違った物だけ）
                // オークのトラップドア: 板の厚さは 0.1825（鉄・銅・ほかの木は表が 0.1825、オークだけ 0.1875）
                "minecraft:trapdoor" => {
                    for v in p.boxes.iter_mut().flatten() {
                        *v = if *v == 0.1875 { 0.1825 } else if *v == 0.8125 { 0.8175 } else { *v };
                    }
                }
                // スイレンの葉の上は 0.09375（表は 0.0156）
                "minecraft:waterlily" => p.boxes = vec![[0.0625, 0.0, 0.0625, 0.9375, 0.09375, 0.9375]],
                // 砥石: 立てて・天井は 1.0 まで、壁付けは上の面 0.875（表は 0.95・0.825。横は 0.825 までで、反対の側より細かった）
                "minecraft:grindstone" => {
                    for v in p.boxes.iter_mut().flatten() {
                        *v = if *v == 0.95 { 1.0 } else if *v == 0.825 { 0.875 } else { *v };
                    }
                }
                // ホッパーの中の底は 0.6875（表は 0.625。止めたホッパーに載せた石が 0.688 で止まる）
                "minecraft:hopper" => p.boxes.iter_mut().filter(|b| b[4] == 0.625).for_each(|b| b[4] = 0.6875),
                // わらのベッドの高さは 0.25（表はふつうのベッドと同じ 0.5625）
                "minecraft:straw_bed" => p.boxes = vec![[0.0, 0.0, 0.0, 1.0, 0.25, 1.0]],
                // 銅のゴーレムの像の高さは 0.875（表は丸ごとの箱）
                n if n.ends_with("copper_golem_statue") => p.boxes = vec![[0.1875, 0.0, 0.1875, 0.8125, 0.875, 0.8125]],
                // 棚キノコの上の面は 0.6875（表は 0.25）
                "minecraft:shelf_mushroom" => p.boxes.iter_mut().for_each(|b| b[4] = 0.6875),
                // 頭の facing_direction 0 は床に置いた形（表は天井に付いた形）
                n if (n.ends_with("_head") || n.ends_with("_skull")) && states.int("facing_direction") == Some(0) => p.boxes = vec![[0.25, 0.0, 0.25, 0.75, 0.5, 0.75]],
                // はしごの facing_direction 0・1 は当たりなし（表は 0 が丸ごとの箱）
                "minecraft:ladder" if matches!(states.int("facing_direction"), Some(0 | 1)) => p.boxes.clear(),
                // 鉄のドア: 表はどの状態も南向きの閉じた形のまま（ほかのドアは向き・開き・左右ごとにある）。BDS は木のドアと同じ形（bp/KaroSt1 の 16 通り）
                "minecraft:iron_door" => p.boxes = vec![door_box(&states)],
                // 階段: 表は minecraft:corner ごとに角の形。BDS は隣のブロックで決める（体の当たりは physics.rs の stair_shape）。矢はいつもまっすぐの形
                n if n.ends_with("_stairs") => p.boxes = stair_box(&states).to_vec(),
                // 醸造台: 表は台（0.125）と棒（1.0）。BDS は真ん中の棒の 0.875 にだけ当たり、台の上（端から 0.2・0.1）は床まで落ちる
                "minecraft:brewing_stand" => p.boxes = vec![[0.4375, 0.0, 0.4375, 0.5625, 0.875, 0.5625]],
                _ => {}
            }
            if let Some(b) = clip_only(name, &states) {
                p.clip = Some(b);
            }
            // 26.70 で増えた状態（dragonfly の表には無い）: どちらの値にも同じ性質を付ける
            match crate::data::added_state(name).filter(|k| states.get(k).is_none()) {
                Some(k) => {
                    for v in 0..2 {
                        let mut s = states.clone();
                        s.insert(k, crate::proto::nbt::Value::Byte(v));
                        blocks.insert(crate::data::network_block_hash(name, &s), p.clone());
                    }
                }
                None => {
                    blocks.insert(hash, p);
                }
            }
        }
        let drop_table = df["drop_table"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|oc| {
                oc.as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| {
                        let items = o["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|i| (i["name"].as_str().unwrap_or("").to_string(), i["meta"].as_u64().unwrap_or(0) as u32, i["count"].as_u64().unwrap_or(1) as u8))
                            .collect();
                        (items, o["p"].as_f64().unwrap_or(0.0) as f32)
                    })
                    .collect()
            })
            .collect();
        // 落とす物の表の直し
        let mut drop_fix = HashMap::new();
        let mut fortune = HashMap::new();
        let mut upper_half = std::collections::HashSet::new();
        for b in df["blocks"].as_array().into_iter().flatten() {
            let name = b["name"].as_str().unwrap_or("");
            let states = states_from_json(&b["states"]);
            let int = |k: &str| states.int(k).unwrap_or(0) as u8;
            // 背の高い草・大きなシダは上下どちらも種を引く。ペールモスのカーペットの upper_block_bit は 2 マスの物ではない
            if int("upper_block_bit") == 1 && !matches!(name, "minecraft:tall_grass" | "minecraft:large_fern" | "minecraft:pale_moss_carpet") {
                upper_half.insert(crate::data::network_block_hash(name, &states));
            }
            let f = match name.trim_start_matches("minecraft:") {
                "coal_ore" | "deepslate_coal_ore" | "diamond_ore" | "deepslate_diamond_ore" | "emerald_ore" | "deepslate_emerald_ore" | "lapis_ore" | "deepslate_lapis_ore"
                | "quartz_ore" | "nether_gold_ore" | "copper_ore" | "deepslate_copper_ore" | "iron_ore" | "deepslate_iron_ore" | "gold_ore" | "deepslate_gold_ore"
                | "amethyst_cluster" => Some(Fortune::Ore),
                "redstone_ore" | "lit_redstone_ore" | "deepslate_redstone_ore" | "lit_deepslate_redstone_ore" => Some(Fortune::Uniform(0)),
                "glowstone" => Some(Fortune::Uniform(4)),
                "melon_block" => Some(Fortune::Uniform(9)),
                "nether_wart" if int("age") >= 3 => Some(Fortune::Uniform(0)),
                "gravel" => Some(Fortune::Gravel),
                _ => None,
            };
            if let Some(f) = f {
                fortune.insert(crate::data::network_block_hash(name, &states), f);
            }
            let fix = match name.trim_start_matches("minecraft:") {
                "reinforced_deepslate" => DropFix::Nothing,
                "sweet_berry_bush" if int("growth") < 2 => DropFix::Nothing,
                "amethyst_cluster" => DropFix::Amethyst,
                "red_mushroom_block" => DropFix::Mushroom("minecraft:red_mushroom"),
                "brown_mushroom_block" => DropFix::Mushroom("minecraft:brown_mushroom"),
                "melon_stem" => DropFix::Stem("minecraft:melon_seeds", int("growth")),
                "pumpkin_stem" => DropFix::Stem("minecraft:pumpkin_seeds", int("growth")),
                "twisting_vines" | "weeping_vines" => DropFix::Vines,
                "oak_leaves" => DropFix::Leaves(Some("minecraft:oak_sapling"), true),
                "dark_oak_leaves" => DropFix::Leaves(Some("minecraft:dark_oak_sapling"), true),
                "birch_leaves" => DropFix::Leaves(Some("minecraft:birch_sapling"), false),
                "spruce_leaves" => DropFix::Leaves(Some("minecraft:spruce_sapling"), false),
                "jungle_leaves" => DropFix::Leaves(Some("minecraft:jungle_sapling"), false),
                "acacia_leaves" => DropFix::Leaves(Some("minecraft:acacia_sapling"), false),
                "cherry_leaves" => DropFix::Leaves(Some("minecraft:cherry_sapling"), false),
                "pale_oak_leaves" => DropFix::Leaves(Some("minecraft:pale_oak_sapling"), false),
                "orange_poplar_leaves" | "red_poplar_leaves" | "yellow_poplar_leaves" => DropFix::Leaves(Some("minecraft:poplar_sapling"), false),
                "azalea_leaves" => DropFix::Leaves(Some("minecraft:azalea"), false),
                "azalea_leaves_flowered" => DropFix::Leaves(Some("minecraft:flowering_azalea"), false),
                "mangrove_leaves" => DropFix::Leaves(None, false),
                "short_grass" => DropFix::Grass("minecraft:short_grass", 1),
                "tall_grass" => DropFix::Grass("minecraft:short_grass", 2),
                "fern" => DropFix::Grass("minecraft:fern", 1),
                "large_fern" => DropFix::Grass("minecraft:fern", 2),
                "sweet_berry_bush" if int("growth") == 2 => DropFix::Range("minecraft:sweet_berries", 1, 2, true, true),
                "sweet_berry_bush" => DropFix::Range("minecraft:sweet_berries", 2, 3, true, true),
                "creaking_heart" => DropFix::Range("minecraft:resin_clump", 1, 3, true, false),
                // 表は 200 回引いた割合で少しずつ偏っていた。最小〜最大が同じ割合（幸運は上の Fortune で足す）
                "nether_wart" if int("age") >= 3 => DropFix::Range("minecraft:nether_wart", 2, 4, false, true),
                "melon_block" => DropFix::Range("minecraft:melon_slice", 3, 7, false, false),
                "glowstone" => DropFix::Range("minecraft:glowstone_dust", 2, 4, false, false),
                "redstone_ore" | "lit_redstone_ore" | "deepslate_redstone_ore" | "lit_deepslate_redstone_ore" => DropFix::Range("minecraft:redstone", 4, 5, false, false),
                "sea_lantern" => DropFix::Range("minecraft:prismarine_crystals", 2, 3, false, false),
                "wheat" if int("growth") >= 7 => DropFix::Grain("minecraft:wheat", 1, "minecraft:wheat_seeds"),
                "beetroot" if int("growth") >= 7 => DropFix::Grain("minecraft:beetroot", 2, "minecraft:beetroot_seeds"),
                "carrots" if int("growth") >= 7 => DropFix::Root("minecraft:carrot", false),
                "potatoes" if int("growth") >= 7 => DropFix::Root("minecraft:potato", true),
                "cocoa" if int("age") >= 2 => DropFix::Always("minecraft:cocoa_beans", 3, true),
                "gilded_blackstone" => DropFix::Gilded,
                "snow_layer" => DropFix::SnowLayer(int("height")),
                "chorus_plant" => DropFix::HalfChorus,
                "wildflowers" => DropFix::Always("minecraft:wildflowers", int("growth") + 1, true),
                "leaf_litter" => DropFix::Always("minecraft:leaf_litter", int("growth") + 1, true),
                "ice_crystal" => DropFix::Always("minecraft:ice_crystal", 1, true),
                "icicle" => DropFix::Always("minecraft:icicle", 1, true),
                "cave_vines_body_with_berries" | "cave_vines_head_with_berries" => DropFix::Always("minecraft:glow_berries", 1, true),
                "composter" if int("composter_fill_level") >= 8 => DropFix::List(&[("minecraft:composter", 1), ("minecraft:bone_meal", 1)]),
                "netherreactor" => DropFix::List(&[("minecraft:diamond", 3), ("minecraft:iron_ingot", 6)]),
                "torchflower_crop" => DropFix::SilkAs("minecraft:torchflower_seeds"),
                "pitcher_crop" if int("growth") >= 4 => DropFix::SilkAs("minecraft:pitcher_plant"),
                "brittle_ice" => DropFix::SilkAs("minecraft:brittle_ice"),
                "ender_chest" => DropFix::SilkAs("minecraft:ender_chest"),
                "calibrated_sculk_sensor" => DropFix::SilkAs("minecraft:calibrated_sculk_sensor"),
                "infested_cobblestone" => DropFix::SilkAs("minecraft:cobblestone"),
                "infested_stone_bricks" => DropFix::SilkAs("minecraft:stone_bricks"),
                "infested_mossy_stone_bricks" => DropFix::SilkAs("minecraft:mossy_stone_bricks"),
                "infested_cracked_stone_bricks" => DropFix::SilkAs("minecraft:cracked_stone_bricks"),
                "infested_chiseled_stone_bricks" => DropFix::SilkAs("minecraft:chiseled_stone_bricks"),
                "tube_coral_fan" | "tube_coral_wall_fan" => DropFix::SilkAs("minecraft:tube_coral_fan"),
                "brain_coral_fan" | "brain_coral_wall_fan" => DropFix::SilkAs("minecraft:brain_coral_fan"),
                "bubble_coral_fan" | "bubble_coral_wall_fan" => DropFix::SilkAs("minecraft:bubble_coral_fan"),
                "fire_coral_fan" | "fire_coral_wall_fan" => DropFix::SilkAs("minecraft:fire_coral_fan"),
                "horn_coral_fan" | "horn_coral_wall_fan" => DropFix::SilkAs("minecraft:horn_coral_fan"),
                "dead_tube_coral_fan" | "dead_tube_coral_wall_fan" => DropFix::SilkAs("minecraft:dead_tube_coral_fan"),
                "dead_brain_coral_fan" | "dead_brain_coral_wall_fan" => DropFix::SilkAs("minecraft:dead_brain_coral_fan"),
                "dead_bubble_coral_fan" | "dead_bubble_coral_wall_fan" => DropFix::SilkAs("minecraft:dead_bubble_coral_fan"),
                "dead_fire_coral_fan" | "dead_fire_coral_wall_fan" => DropFix::SilkAs("minecraft:dead_fire_coral_fan"),
                "dead_horn_coral_fan" | "dead_horn_coral_wall_fan" => DropFix::SilkAs("minecraft:dead_horn_coral_fan"),
                "unpowered_comparator" | "powered_comparator" | "unpowered_repeater" | "powered_repeater" | "daylight_detector_inverted" | "lit_redstone_lamp" | "underwater_tnt" | "petrified_oak_slab" => DropFix::SilkSame,
                n if n.ends_with("wall_sign") => DropFix::SilkSame,
                "short_dry_grass" => DropFix::Plant("minecraft:short_dry_grass", 1, 1),
                "tall_dry_grass" => DropFix::Plant("minecraft:tall_dry_grass", 1, 1),
                "deadbush" => DropFix::DeadBush,
                "hanging_roots" => DropFix::Plant("minecraft:hanging_roots", 1, 1),
                "bush" => DropFix::Plant("minecraft:bush", 1, 1),
                "pale_hanging_moss" => DropFix::Plant("minecraft:pale_hanging_moss", 1, 1),
                "seagrass" => DropFix::Plant("minecraft:seagrass", 1, 0),
                // 小さなドリップリーフ: ハサミだけが自分を落とす（minecraft.wiki「Small Dripleaf」: Shears are the only tool that drops the block itself）。
                // 上下どちらを壊しても 1 つ（もう半分は落とさずに消える）。
                // BDS 1.26.70.3 で半分だけ置いて壊すと、上半分は 1 つ・下半分は 0（4 回ずつ）。両方そろった株の下を壊したときは測っていないので、下も 1 つのまま
                "small_dripleaf_block" => DropFix::Plant("minecraft:small_dripleaf_block", 1, 0),
                "glow_lichen" => DropFix::Plant("minecraft:glow_lichen", (states.int("multi_face_direction_bits").unwrap_or(0) as u32).count_ones() as u8, 0),
                "sculk_vein" => DropFix::Plant("minecraft:sculk_vein", 0, (states.int("multi_face_direction_bits").unwrap_or(0) as u32).count_ones() as u8),
                "infested_stone" => DropFix::SilkAs("minecraft:stone"),
                "infested_deepslate" => DropFix::SilkAs("minecraft:deepslate"),
                "turtle_egg" => DropFix::SilkN("minecraft:turtle_egg", match states.str("turtle_egg_count") { Some("two_egg") => 2, Some("three_egg") => 3, Some("four_egg") => 4, _ => 1 }),
                "bee_nest" => DropFix::SilkAs("minecraft:bee_nest"),
                "chiseled_bookshelf" => DropFix::SilkAs("minecraft:chiseled_bookshelf"),
                "mushroom_stem" => DropFix::SilkAs("minecraft:mushroom_stem"),
                "resin_clump" => DropFix::Always("minecraft:resin_clump", (states.int("multi_face_direction_bits").unwrap_or(0) as u32).count_ones() as u8, true),
                "snow" => DropFix::NeedShovel,
                "sculk" => DropFix::SilkAs("minecraft:sculk"),
                "sculk_catalyst" => DropFix::SilkAs("minecraft:sculk_catalyst"),
                "sculk_sensor" => DropFix::SilkAs("minecraft:sculk_sensor"),
                "sculk_shrieker" => DropFix::SilkAs("minecraft:sculk_shrieker"),
                "large_amethyst_bud" => DropFix::SilkAs("minecraft:large_amethyst_bud"),
                "medium_amethyst_bud" => DropFix::SilkAs("minecraft:medium_amethyst_bud"),
                "small_amethyst_bud" => DropFix::SilkAs("minecraft:small_amethyst_bud"),
                "web" => DropFix::Web,
                "pitcher_crop" if int("growth") < 4 => DropFix::PitcherPod,
                "petrified_oak_double_slab" => DropFix::TwoOakSlabs,
                _ => continue,
            };
            // 26.70 で増えた状態（リピーターの locked）は、上の blocks と同じくどちらの値にも付ける
            match crate::data::added_state(name).filter(|k| states.get(k).is_none()) {
                Some(k) => {
                    for v in 0..2 {
                        let mut s = states.clone();
                        s.insert(k, Value::Byte(v));
                        drop_fix.insert(crate::data::network_block_hash(name, &s), fix);
                    }
                }
                None => {
                    drop_fix.insert(crate::data::network_block_hash(name, &states), fix);
                }
            }
        }
        let mut t = Tables { items, by_id, by_name, blocks: blocks.into_iter().collect(), drop_table, drop_fix, upper_half, fortune, recipes: HashMap::new(), user_data_recipes: Default::default(), made_nbt: HashMap::new(), creative: HashMap::new(), shield_id, item_blocks: HashMap::new(), workbenches: Default::default(), addon_foods: HashMap::new(), replaced: Default::default(), brewing: vec![], brewing_containers: vec![], smelt_pack: HashMap::new(), recipe_replaced: Default::default(), bundle_ids: Default::default() };
        t.load_recipes(&v.recipes, remap);
        t.load_creative(creative);
        // クリエイティブの一覧の見本のうち、BDS が /give・落とし物・ブロックを選ぶ（ピック）で使わない状態の物は、BDS の使う状態に直す。
        // BDS 1.26.70.3 で全部のブロックのアイテム（1042 種）を give して測ると、違ったのはこの 4 つだけ（一覧は見本の向き:
        // ドロッパー・ディスペンサーは facing_direction 3、ピストンは 1。BDS が渡すのは facing_direction 0）。
        // 12/19 #1588・#1545「ドロッパーが重ねられない」: KDS は一覧の向きで渡していたので、BDS のころに手に入れた物（保存の Block が向き 0）と
        // 統合版の中では別の物になり、重ならなかった（tools: ticket-ops/incident-1588/swimdrop）
        for (name, states) in [
            ("minecraft:dropper", &[("facing_direction", Value::Int(0)), ("triggered_bit", Value::Byte(0))][..]),
            ("minecraft:dispenser", &[("facing_direction", Value::Int(0)), ("triggered_bit", Value::Byte(0))][..]),
            ("minecraft:piston", &[("facing_direction", Value::Int(0))][..]),
            ("minecraft:sticky_piston", &[("facing_direction", Value::Int(0))][..]),
        ] {
            if let Some(&i) = t.by_name.get(name) {
                let mut c = Compound::new();
                for (k, v) in states {
                    c.insert(*k, v.clone());
                }
                t.item_blocks.insert((t.items[i].id, 0), crate::data::network_block_hash(name, &c));
            }
        }
        for c in t.creative.values() {
            if c.block_rid != 0 {
                t.item_blocks.entry((c.id, c.meta)).or_insert(c.block_rid);
            }
        }
        t
    }

    fn load_recipes(&mut self, json: &[u8], remap: &HashMap<i16, i16>) {
        let rm = |id: i16| remap.get(&id).copied().unwrap_or(id);
        let r: serde_json::Value = serde_json::from_slice(json).expect("recipes.json");
        let desc = |d: &serde_json::Value| -> (Descriptor, u32) {
            let c = d["Count"].as_u64().unwrap_or(0) as u32;
            let dd = &d["Descriptor"];
            let de = if let Some(n) = dd["Name"].as_str() {
                let m = dd["MetadataValue"].as_u64().unwrap_or(0) as u32;
                Descriptor::Item { name: n.to_string(), meta: if m == 32767 { None } else { Some(m) } }
            } else if let Some(nid) = dd["NetworkID"].as_i64() {
                let m = dd["MetadataValue"].as_u64().unwrap_or(0) as u32;
                let name = self.by_id.get(&rm(nid as i16)).map(|&i| self.items[i].name.clone()).unwrap_or_default();
                Descriptor::Item { name, meta: if m == 32767 { None } else { Some(m) } }
            } else if let Some(t) = dd["Tag"].as_str() {
                Descriptor::Tag(t.to_string())
            } else if c == 0 {
                Descriptor::Any
            } else {
                Descriptor::Other
            };
            (de, c)
        };
        let out = |o: &serde_json::Value| Stack {
            id: rm(o["NetworkID"].as_i64().unwrap_or(0) as i16),
            meta: o["MetadataValue"].as_u64().unwrap_or(0) as u32,
            count: o["Count"].as_u64().unwrap_or(1) as u8,
            block_rid: o["BlockRuntimeID"].as_u64().unwrap_or(0) as u32,
            nbt: recipe_nbt(&o["NBTData"]),
            stack_id: 0,
        };
        for kind in ["shaped", "shapeless", "user_data_shapeless", "shaped_chemistry", "shapeless_chemistry"] {
            for x in r[kind].as_array().into_iter().flatten() {
                let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
                if kind == "user_data_shapeless" {
                    self.user_data_recipes.insert(nid as u32);
                }
                let outputs: Vec<Stack> = x["Output"].as_array().into_iter().flatten().map(out).collect();
                for o in &outputs {
                    // 星の入った花火は「その物の素の形」ではないので覚えない
                    let plain = |n: &Compound| !matches!(n.compound("Fireworks").and_then(|f| f.get("Explosions")), Some(Value::List(_, l)) if !l.is_empty());
                    if let Some(n) = o.nbt.as_ref().filter(|n| plain(n)) {
                        self.made_nbt.entry((o.id, o.meta)).or_insert_with(|| n.clone());
                    }
                }
                let shape = x["Width"].as_u64().map(|w| (w as u32, x["Height"].as_u64().unwrap_or(1) as u32));
                self.recipes.insert(
                    nid as u32,
                    Recipe {
                        id: x["RecipeID"].as_str().unwrap_or("").to_string(),
                        block: x["Block"].as_str().unwrap_or("").to_string(),
                        inputs: x["Input"].as_array().into_iter().flatten().map(desc).collect(),
                        outputs,
                        shape,
                    },
                );
            }
        }
        // 地図製作台の特別なレシピ（multi。番号は BDS のまま。中身は inventory.rs の cartography が作る）
        // UUID の意味は PocketMine-MP の MultiRecipe の表による
        for x in r["multi"].as_array().into_iter().flatten() {
            let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
            let kind = match x["UUID"].as_str().unwrap_or("") {
                "442d85ed-8272-4543-a6f1-418f90ded05d" => "cartography_clone",
                "8b36268c-1829-483c-a0f1-993b7156a8f2" => "cartography_extend",
                "98c84b38-1085-46bd-b1ce-dd38c159e6cc" => "cartography_upgrade",
                "602234e4-cac1-4353-8bb7-b1ebff70024b" => "cartography_lock",
                // 作業台の特別なもの（盾の模様・旗の写しなど。inventory.rs の crafting_multi が並べた物で決める）
                _ => "crafting_multi",
            };
            let block = if kind == "crafting_multi" { "crafting_table" } else { "cartography_table" };
            self.recipes.insert(nid as u32, Recipe { id: kind.to_string(), block: block.into(), inputs: vec![], outputs: vec![], shape: None });
        }
        // 鍛冶台の装飾（出来上がりは元の防具に tag.Trim。inventory.rs の smithing）
        for x in r["smithing_trim"].as_array().into_iter().flatten() {
            let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
            self.recipes.insert(
                nid as u32,
                Recipe { id: x["RecipeID"].as_str().unwrap_or("").to_string(), block: x["Block"].as_str().unwrap_or("").to_string(), inputs: vec![desc(&x["Template"]), desc(&x["Base"]), desc(&x["Addition"])], outputs: vec![], shape: None },
            );
        }
        // 醸造台
        let id = |v: &serde_json::Value| rm(v.as_i64().unwrap_or(0) as i16);
        let meta = |v: &serde_json::Value| v.as_u64().unwrap_or(0) as u32;
        for x in r["potion"].as_array().into_iter().flatten() {
            self.brewing.push(Brew {
                input: (id(&x["InputPotionID"]), meta(&x["InputPotionMetadata"])),
                reagent: (id(&x["ReagentItemID"]), meta(&x["ReagentItemMetadata"])),
                output: (id(&x["OutputPotionID"]), meta(&x["OutputPotionMetadata"])),
            });
        }
        for x in r["potion_container"].as_array().into_iter().flatten() {
            self.brewing_containers.push((id(&x["InputItemID"]), id(&x["ReagentItemID"]), id(&x["OutputItemID"])));
        }
        for kind in ["smithing_transform"] {
            for x in r[kind].as_array().into_iter().flatten() {
                let Some(nid) = x["RecipeNetworkID"].as_u64() else { continue };
                self.recipes.insert(
                    nid as u32,
                    Recipe {
                        id: x["RecipeID"].as_str().unwrap_or("").to_string(),
                        block: x["Block"].as_str().unwrap_or("").to_string(),
                        inputs: vec![desc(&x["Template"]), desc(&x["Base"]), desc(&x["Addition"])],
                        outputs: vec![out(&x["Result"])],
                        shape: None,
                    },
                );
            }
        }
    }

    /// 作業台で作る物の中の情報（花火・花火の星・旗）が無ければ補う。保存から読む時に使う。
    /// 12/25 #1640: 前の版の KDS はレシピの出来上がりにこれを付けていなかった。持っている花火（中の情報つき）の上へ新しく作った花火を重ねられず、
    /// クラフトを「違う物の上に置こうとした」で断っていた。その間に作られて残っている品も、ここで本来の形に戻る
    pub fn fill_made(&self, s: &mut Stack, name: &str) {
        // 12/26 までの KDS が作った旗の盾: 種類（Type）が無く、模様が無いと空の Patterns が付いていた（craft_special.rs）
        if name == "minecraft:shield" {
            if let Some(n) = s.nbt.as_mut().filter(|n| n.get("Base").is_some() && n.get("Type").is_none()) {
                n.0.retain(|(k, v)| k != "Patterns" || !matches!(v, Value::List(_, l) if l.is_empty()));
                n.insert("Type", Value::Int(0));
            }
            return;
        }
        if !(name.starts_with("minecraft:firework_") || name == "minecraft:banner") {
            return;
        }
        let Some(made) = self.made_nbt.get(&(s.id, s.meta)) else { return };
        if s.nbt.as_ref().is_some_and(|n| made.0.iter().any(|(k, _)| n.get(k).is_some())) {
            return;
        }
        let n = s.nbt.get_or_insert_with(Compound::new);
        for (k, v) in &made.0 {
            n.insert(k.clone(), v.clone());
        }
    }

    /// BDS の CreativeContent: groups（u8 category・string・Item）, items（varu32 番号・Item・varu32 group）
    fn load_creative(&mut self, body: &[u8]) {
        let mut r = Reader::new(body);
        let read_item = |r: &mut Reader| -> crate::proto::io::Result<Stack> {
            let id = r.vari32()? as i16;
            let count = r.u16()? as u8;
            let meta = r.varu32()?;
            let block_rid = r.vari32()? as u32;
            let extra = r.byte_slice()?;
            Ok(Stack { id, meta, count, block_rid, nbt: parse_extra(extra), stack_id: 0 })
        };
        let res = (|| -> crate::proto::io::Result<()> {
            let ng = r.varu32()?;
            for _ in 0..ng {
                r.u8()?;
                r.string()?;
                read_item(&mut r)?;
            }
            let n = r.varu32()?;
            for _ in 0..n {
                let cid = r.varu32()?;
                let it = read_item(&mut r)?;
                r.varu32()?;
                self.creative.insert(cid, it);
            }
            Ok(())
        })();
        if let Err(e) = res {
            eprintln!("クリエイティブの一覧を読めない: {e}");
        }
    }

    pub fn info(&self, id: i16) -> Option<&ItemInfo> {
        self.by_id.get(&id).map(|&i| &self.items[i])
    }
    pub fn by_name_mut(&mut self, name: &str) -> Option<&mut ItemInfo> {
        self.by_name.get(name).map(|&i| &mut self.items[i])
    }
    /// (アイテム, meta) → 置くブロック を足す（addon.rs）
    pub fn add_item_block(&mut self, id: i16, meta: u32, block: u32) {
        self.item_blocks.entry((id, meta)).or_insert(block);
    }
    pub fn by_name(&self, name: &str) -> Option<&ItemInfo> {
        self.by_name.get(name).map(|&i| &self.items[i])
    }
    pub fn max_count(&self, id: i16) -> u8 {
        self.info(id).map(|i| i.max_count).unwrap_or(64)
    }
    pub fn name(&self, id: i16) -> &str {
        self.info(id).map(|i| i.name.as_str()).unwrap_or("minecraft:air")
    }
}

/// 小さな乱数（xorshift）。ドロップや向きのばらつきに使う。
pub struct Rng(u64);

impl Rng {
    pub fn new() -> Self {
        let mut b = [0u8; 8];
        let _ = getrandom::fill(&mut b);
        Rng(u64::from_le_bytes(b) | 1)
    }
    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// 0 以上 1 未満
    pub fn f32(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// 決まった種から（エンチャントテーブルの候補を、見せた物と付ける物でそろえる）
    pub fn seeded(seed: u64) -> Self {
        let mut r = Rng(seed | 1);
        for _ in 0..4 {
            r.next();
        }
        r
    }
    /// 0 以上 n 未満（n <= 0 なら 0）
    pub fn below(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        (self.next() % n as u64) as i32
    }
    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

/// ドアの板（厚さ 3/16）。閉じていれば向きの反対の縁（南向き = 西の縁・西 = 北・北 = 東・東 = 南）、開くと、左開きは次の縁・右開きは前の縁
fn door_box(st: &Compound) -> [f32; 6] {
    let d = match st.str("minecraft:cardinal_direction") {
        Some("south") => 0,
        Some("west") => 1,
        Some("north") => 2,
        _ => 3,
    };
    let at = match (st.int("open_bit") == Some(1), st.int("door_hinge_bit") == Some(1)) {
        (false, _) => d,
        (true, false) => (d + 1) % 4,
        (true, true) => (d + 3) % 4,
    };
    match at {
        0 => [0.0, 0.0, 0.0, 0.1875, 1.0, 1.0],
        1 => [0.0, 0.0, 0.0, 1.0, 1.0, 0.1875],
        2 => [0.8125, 0.0, 0.0, 1.0, 1.0, 1.0],
        _ => [0.0, 0.0, 0.8125, 1.0, 1.0, 1.0],
    }
}

/// まっすぐな階段の板と高い側（weirdo_direction 0 東・1 西・2 南・3 北）
fn stair_box(st: &Compound) -> [[f32; 6]; 2] {
    let (a, b, c, d) = if st.int("upside_down_bit") == Some(1) { (0.5, 1.0, 0.0, 0.5) } else { (0.0, 0.5, 0.5, 1.0) };
    let hi = match st.int("weirdo_direction") {
        Some(0) | None => [0.5, c, 0.0, 1.0, d, 1.0],
        Some(1) => [0.0, c, 0.0, 0.5, d, 1.0],
        Some(2) => [0.0, c, 0.5, 1.0, d, 1.0],
        _ => [0.0, c, 0.0, 1.0, d, 0.5],
    };
    [[0.0, a, 0.0, 1.0, b, 1.0], hi]
}

/// 投げた物・矢・見通しにだけ違う形で当たる物（体・落ちた物の当たりは boxes のまま）。
/// BDS 1.26.70.3 12/24: 全ブロックへ真上から 9 点（bp/KaroSh2）、103 種へ真上から 45 点と真横から 64 本（bp/KaroAr1）の矢で測った
fn clip_only(name: &str, st: &Compound) -> Option<Vec<[f32; 6]>> {
    let on = |k: &str| st.int(k) == Some(1);
    Some(match name {
        // ホッパー: 上の段は中までふさがっていて、下は真ん中の箱と口だけ
        "minecraft:hopper" => {
            let mouth = match st.int("facing_direction") {
                Some(2) => [0.375, 0.25, 0.0, 0.625, 0.5, 0.25],
                Some(3) => [0.375, 0.25, 0.75, 0.625, 0.5, 1.0],
                Some(4) => [0.0, 0.25, 0.375, 0.25, 0.5, 0.625],
                Some(5) => [0.75, 0.25, 0.375, 1.0, 0.5, 0.625],
                _ => [0.375, 0.0, 0.375, 0.625, 0.25, 0.625],
            };
            vec![[0.0, 0.625, 0.0, 1.0, 1.0, 1.0], [0.25, 0.25, 0.25, 0.75, 0.625, 0.75], mouth]
        }
        "minecraft:brewing_stand" => vec![[0.125, 0.0, 0.125, 0.875, 0.875, 0.875]],
        // コーラスの茎: 横の枝は見ない。下・上につながっていれば、その端まで（BDS 1.26.70.3 12/25・bp/KaroShpA。前は状態の名前が違い、
        // いつも真ん中の 0.125〜0.875 だけで、つながった茎の継ぎ目を矢が抜けた）
        "minecraft:chorus_plant" => vec![[0.125, if on("minecraft:connection_down") { 0.0 } else { 0.125 }, 0.125, 0.875, if on("minecraft:connection_up") { 1.0 } else { 0.875 }, 0.875]],
        "minecraft:cactus" => vec![[0.0625, 0.0, 0.0625, 0.9375, 1.0, 0.9375]],
        // 飾り壺: 真横からの矢は 0.063 で止まる（体の当たりは 0.025〜0.975 のまま。bp/KaroPot1 の、割れる決まりを切った回）
        "minecraft:decorated_pot" => vec![[0.0625, 0.0, 0.0625, 0.9375, 1.0, 0.9375]],
        // 足場: 上の面の四隅だけ（真横からはどの高さも抜ける）
        "minecraft:scaffolding" => [(0.0, 0.0), (0.875, 0.0), (0.0, 0.875), (0.875, 0.875)].map(|(x, z)| [x, 0.98, z, x + 0.125, 1.0, z + 0.125]).to_vec(),
        // 大きなドリップリーフの葉: 真横からはマスのどの高さでも当たる
        "minecraft:big_dripleaf" if on("big_dripleaf_head") && matches!(st.str("big_dripleaf_tilt"), Some("none" | "unstable")) => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        "minecraft:shelf_mushroom" => {
            // 壁の側から見た幅・高さ・奥行き
            let (a, y, d) = if st.int("growth") == Some(0) { (0.1875, 0.5, 0.5) } else { (0.0625, 0.375, 0.6875) };
            vec![match st.str("minecraft:cardinal_direction").or(st.str("cardinal_direction")) {
                Some("north") => [a, y, 1.0 - d, 1.0 - a, 0.6875, 1.0],
                Some("east") => [0.0, y, a, d, 0.6875, 1.0 - a],
                Some("west") => [1.0 - d, y, a, 1.0, 0.6875, 1.0 - a],
                _ => [a, y, 0.0, 1.0 - a, 0.6875, d],
            }]
        }
        _ => return None,
    })
}

/// 塀の当たりの箱と、投げた物に当たる高さ。塀は柱と腕を別々に持たず、つながる方へ端まで延ばした 1 つの箱
/// （まっすぐ南北だけ・東西だけは、幅 0.375・投げた物の高さ 0.8125。ほかは幅 0.5・高さ 1。体の当たりはどれも高さ 1.5）
fn wall_box(st: &Compound) -> ([f32; 6], f32) {
    let on = |k: &str| st.str(k).is_some_and(|v| v != "none");
    let (n, e, s, w) = (on("wall_connection_type_north"), on("wall_connection_type_east"), on("wall_connection_type_south"), on("wall_connection_type_west"));
    let mut b = [if w { 0.0 } else { 0.25 }, 0.0, if n { 0.0 } else { 0.25 }, if e { 1.0 } else { 0.75 }, 1.5, if s { 1.0 } else { 0.75 }];
    if n && s && !e && !w {
        (b[0], b[3]) = (0.3125, 0.6875);
        return (b, 0.8125);
    }
    if e && w && !n && !s {
        (b[2], b[5]) = (0.3125, 0.6875);
        return (b, 0.8125);
    }
    (b, 1.0)
}

impl Tables {
    /// 当たり判定のある箱（ブロックの性質が分からなければ丸ごと 1 つ）。
    pub fn boxes(&self, hash: u32, air: u32) -> Vec<[f32; 6]> {
        if hash == air {
            return vec![];
        }
        match self.blocks.get(&hash) {
            Some(p) => p.boxes.clone(),
            None => vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
        }
    }

    /// 投げた物・矢・見通し・爆発の陰が当たる箱（柵・板ガラス・鉄格子の腕は入っていない。腕まで見るのは mobs::physics の Terrain::clip）
    pub fn clip_boxes(&self, hash: u32, air: u32) -> &[[f32; 6]] {
        const FULL: [[f32; 6]; 1] = [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        if hash == air {
            return &[];
        }
        match self.blocks.get(&hash) {
            Some(p) => p.clip.as_deref().unwrap_or(&p.boxes),
            None => &FULL,
        }
    }

    /// 壊したときのドロップ（持っている道具で）。
    /// 爆発で壊れたブロックの落とす物。中身は destroy と同じ（BDS 1.26.70.3: ツタは無し・クモの巣は糸・雪は雪玉。12/22 par-loot）。
    /// power = 強さで減らすときの強さ（減らさない TNT・ウィザーは None）。減らし方は blast_decay
    pub fn drops_explosion(&self, hash: u32, name: &str, power: Option<f32>, rng: &mut Rng) -> Vec<Stack> {
        let mut out = self.drops_with_right_tool(hash, rng);
        let times = blast_decay(name.trim_start_matches("minecraft:"));
        if let Some(p) = power.filter(|&p| p > 1.0 && times > 0) {
            let keep = (1.0 / p).powi(times);
            for st in out.iter_mut() {
                st.count = (0..st.count).filter(|_| rng.f32() < keep).count() as u8;
            }
            out.retain(|st| st.count > 0);
        }
        out
    }

    fn pick_drops(&self, idx: usize, rng: &mut Rng) -> Vec<Stack> {
        let table = &self.drop_table[idx];
        let mut x = rng.f32();
        let mut chosen = table.last();
        for o in table {
            if x < o.1 {
                chosen = Some(o);
                break;
            }
            x -= o.1;
        }
        let mut out = vec![];
        for (name, meta, count) in chosen.map(|c| c.0.clone()).unwrap_or_default() {
            let Some(info) = self.by_name(&name) else { continue };
            // ブロックのアイテムなら、置くブロックの番号も付ける
            let block_rid = self.item_block(&name, meta);
            out.push(Stack { id: info.id, meta, count, block_rid, nbt: None, stack_id: 0 });
        }
        out
    }

    /// ピストンが壊したときの落とす物: 道具が要るブロックでも落とす（BDS 1.26.70.3: 銅のドア・ドラゴンの卵・枯れ木・クモの巣が落ちた。
    /// 12/10 までは素手で掘ったのと同じで、道具の要る物は何も落とさなかった）
    /// 12/22 par-loot で全ブロックを押し直すと、destroy と同じ（ツタ・ネザースプラウトは無し・クモの巣は糸・段の雪は雪玉）で、
    /// 違うのは何も落とさないコーラスの花だけ
    pub fn drops_pushed(&self, hash: u32, name: &str, rng: &mut Rng) -> Vec<Stack> {
        if name.trim_start_matches("minecraft:") == "chorus_flower" {
            return vec![];
        }
        self.drops_with_right_tool(hash, rng)
    }

    pub fn drops_for(&self, hash: u32, held: Option<&Stack>, rng: &mut Rng) -> (Vec<Stack>, i32) {
        let tool = held.and_then(|h| self.info(h.id)).and_then(|i| i.tool.clone());
        self.drops_with_tool(hash, held, tool, rng)
    }

    /// 道具の種類と段を外から渡す（行動パックの独自の道具は digger から決める。players.rs の held_tool）
    pub fn drops_with_tool(&self, hash: u32, held: Option<&Stack>, tool: Option<(String, u8)>, rng: &mut Rng) -> (Vec<Stack>, i32) {
        let Some(p) = self.blocks.get(&hash) else { return (vec![], 0) };
        let shears = held.map(|h| self.name(h.id) == "minecraft:shears").unwrap_or(false);
        let silk = held.and_then(|h| h.nbt.as_ref()).is_some_and(has_silk_touch);
        // 掘れるか
        let harvest = p.harvest.iter().any(|(k, lv)| {
            k == "hand"
                || (k == "shears" && shears)
                || tool.as_ref().is_some_and(|(t, tier)| t == k && *tier >= *lv)
        });
        // シルクタッチで自分自身を落とす物は、道具の種類を問わない（スカルク・アメジストの芽。BDS 1.26.70.3 で測った）
        let silk_any = silk && matches!(self.drop_fix.get(&hash), Some(DropFix::SilkAs(_) | DropFix::SilkN(..) | DropFix::Plant(..)));
        if !harvest && !silk_any {
            return (vec![], 0);
        }
        let which = if shears && p.harvest.iter().any(|(k, _)| k == "shears") && p.effective.iter().any(|e| e == "shears") {
            2
        } else if silk && self.drop_fix.get(&hash) != Some(&DropFix::SilkSame) {
            1
        } else {
            0
        };
        let xp = if silk { 0 } else { rng.range(p.xp[0], p.xp[1]) };
        let lvl = if silk || which != 0 { 0 } else { held.map(|h| super::enchant::level(h, 18)).unwrap_or(0) };
        if let Some(out) = self.fixed_drops(hash, tool.as_ref().map(|(t, _)| t.as_str()), shears, silk, lvl, rng) {
            return (self.apply_fortune(hash, lvl, out, rng), xp);
        }
        // 落とす物が無くても経験値は出る（スカルク系）
        let Some(idx) = p.drops[which].or(p.drops[0]) else { return (vec![], xp) };
        let out = self.pick_drops(idx, rng);
        (self.apply_fortune(hash, lvl, out, rng), xp)
    }

    /// 幸運（fortune）で落とす数を増やす（シルクタッチ・ハサミのときは呼ばない＝lvl 0）。
    /// 鉱石が石のまま落ちる（＝表の hand が鉱石そのもの）ときは増やさない
    fn apply_fortune(&self, hash: u32, lvl: i32, mut out: Vec<Stack>, rng: &mut Rng) -> Vec<Stack> {
        if lvl <= 0 {
            return out;
        }
        let Some(f) = self.fortune.get(&hash).copied() else { return out };
        if f == Fortune::Gravel {
            let chance = [0.1, 0.14, 0.25, 1.0][lvl.clamp(0, 3) as usize];
            let flint = rng.f32() < chance;
            let name = if flint { "minecraft:flint" } else { "minecraft:gravel" };
            if let Some(i) = self.by_name(name) {
                return vec![Stack { id: i.id, meta: 0, count: 1, block_rid: self.item_block(name, 0), nbt: None, stack_id: 0 }];
            }
            return out;
        }
        for st in out.iter_mut() {
            let name = self.name(st.id);
            // 鉱石や作物のブロックそのものは増やさない（シルクタッチ相当の表）
            if name.ends_with("_ore") || name == "minecraft:glowstone" || name == "minecraft:sea_lantern" || name == "minecraft:melon_block" {
                continue;
            }
            let c = st.count as i32;
            let n = match f {
                Fortune::Ore => {
                    let m = (rng.below(lvl + 2) - 1).max(0) + 1;
                    c * m
                }
                Fortune::Uniform(max) => {
                    let n = c + rng.range(0, lvl);
                    if max > 0 { n.min(max as i32) } else { n }
                }
                Fortune::Gravel => c,
            };
            st.count = n.clamp(0, 64) as u8;
        }
        out
    }

    /// 表が BDS と違うブロックの落とす物（決まりが無い・表のままでよいときは None）
    fn fixed_drops(&self, hash: u32, tool: Option<&str>, shears: bool, silk: bool, lvl: i32, rng: &mut Rng) -> Option<Vec<Stack>> {
        let fix = *self.drop_fix.get(&hash)?;
        let mk = |name: &str, count: i32| -> Vec<Stack> {
            match self.by_name(name) {
                Some(i) if count > 0 => vec![Stack { id: i.id, meta: 0, count: count.min(64) as u8, block_rid: self.item_block(name, 0), nbt: None, stack_id: 0 }],
                _ => vec![],
            }
        };
        Some(match fix {
            DropFix::Nothing => vec![],
            DropFix::Leaves(..) if silk || shears => return None,
            DropFix::Leaves(sapling, apple) => {
                let l = lvl.clamp(0, 3) as usize;
                let mut v = vec![];
                if let Some(s) = sapling {
                    if rng.f32() < [0.05, 0.0625, 0.083_333, 0.1][l] {
                        v.extend(mk(s, 1));
                    }
                }
                if rng.f32() < [0.02, 0.025, 0.033_333, 0.1][l] {
                    v.extend(mk("minecraft:stick", 1));
                }
                if apple && rng.f32() < [0.005, 0.005_556, 0.006_25, 0.008_333][l] {
                    v.extend(mk("minecraft:apple", 1));
                }
                v
            }
            DropFix::Grass(name, n) if shears => mk(name, n as i32),
            DropFix::Grass(..) => mk("minecraft:wheat_seeds", (rng.f32() < 0.125) as i32),
            DropFix::DeadBush if shears => mk("minecraft:deadbush", 1),
            DropFix::DeadBush => mk("minecraft:stick", rng.range(0, 2)),
            DropFix::Range(_, _, _, _, false) if silk => return None,
            DropFix::Range(name, lo, hi, bonus, _) => mk(name, rng.range(lo as i32, hi as i32) + if bonus { rng.range(0, lvl) } else { 0 }),
            DropFix::Grain(name, max, seed) => {
                let mut v = mk(name, rng.range(1, max as i32));
                v.extend(mk(seed, (0..3 + lvl).filter(|_| rng.f32() < 8.0 / 15.0).count() as i32));
                v
            }
            DropFix::Root(name, poison) => {
                let mut v = mk(name, 1 + (0..3 + 2 * lvl).filter(|_| rng.f32() < 8.0 / 15.0).count() as i32);
                if poison && rng.f32() < 0.02 {
                    v.extend(mk("minecraft:poisonous_potato", 1));
                }
                v
            }
            DropFix::Gilded if silk => return None,
            DropFix::Gilded if rng.f32() < [0.1, 0.142_857, 0.25, 1.0][lvl.clamp(0, 3) as usize] => mk("minecraft:gold_nugget", rng.range(2, 5)),
            DropFix::Gilded => mk("minecraft:gilded_blackstone", 1),
            DropFix::SnowLayer(h) if silk && h >= 7 => mk("minecraft:snow", 1),
            DropFix::SnowLayer(h) if silk => mk("minecraft:snow_layer", h as i32 + 1),
            DropFix::SnowLayer(h) => mk("minecraft:snowball", ((h as i32 + 1) / 2).max(1)),
            DropFix::HalfChorus => mk("minecraft:chorus_fruit", (rng.f32() < 0.5) as i32),
            DropFix::List(l) => l.iter().flat_map(|&(n, c)| mk(n, c as i32)).collect(),
            DropFix::SilkN(name, n) if silk => mk(name, n as i32),
            DropFix::SilkN(..) | DropFix::SilkSame => return None,
            DropFix::Amethyst if silk => return None,
            DropFix::Amethyst => mk("minecraft:amethyst_shard", if tool == Some("pickaxe") { 4 } else { 2 }),
            DropFix::Mushroom(_) if silk => return None,
            DropFix::Mushroom(m) => mk(m, rng.range(-6, 2)),
            DropFix::Stem(seed, growth) => mk(seed, (0..3).filter(|_| rng.f32() < (growth as f32 + 1.0) / 15.0).count() as i32),
            DropFix::Plant(name, n, _) if shears => mk(name, n as i32),
            DropFix::Plant(name, _, n) if silk => mk(name, n as i32),
            DropFix::Plant(..) => return None,
            DropFix::SilkAs(name) if silk => mk(name, 1),
            DropFix::SilkAs(_) => return None,
            DropFix::Always(name, n, with_silk) if with_silk || !silk => mk(name, n as i32),
            DropFix::Always(..) => return None,
            // つるはし・斧のシルクタッチでは何も落ちない（12/22 実測）
            DropFix::NeedShovel if tool == Some("shovel") => return None,
            DropFix::NeedShovel => vec![],
            // ハサミは素手と同じ（BDS 1.26.70.3 で測った。シルクタッチだけ必ず落ちる）
            DropFix::Vines if silk => return None,
            DropFix::Vines if rng.f32() < [0.33, 0.55, 0.77, 1.0][lvl.clamp(0, 3) as usize] => return None,
            DropFix::Vines => vec![],
            // シルクタッチだけでは巣は落ちない（剣＋シルクは糸・シャベル＋シルクは何も。BDS 1.26.70.3）
            DropFix::Web if shears => mk("minecraft:web", 1),
            DropFix::Web if tool == Some("sword") => mk("minecraft:string", 1),
            DropFix::Web => vec![],
            DropFix::PitcherPod => mk("minecraft:pitcher_pod", 1),
            DropFix::TwoOakSlabs => mk("minecraft:oak_slab", 2),
        })
    }

    /// 適正な道具で壊したときに落とす物（シルクタッチ・ハサミなし）。/setblock・/fill の destroy が使う
    /// （BDS 1.26.70.3: destroy は石や鉱石も落とす＝道具が要るブロックも掘れた扱い。12/10 tools/use-cmp/drops.py）
    pub fn drops_with_right_tool(&self, hash: u32, rng: &mut Rng) -> Vec<Stack> {
        let Some(p) = self.blocks.get(&hash) else { return vec![] };
        // ドア・ヒマワリなどの上の半分（BDS 1.26.70.3: destroy・爆発・ピストンのどれで上を壊しても、合わせて 1 つ）
        if self.upper_half.contains(&hash) {
            return vec![];
        }
        // ハサミでしか採れない物（ツタ・ネザースプラウト）は落とさない。クモの巣は糸（BDS）。アメジストの塊は 2（ツルハシなしの数）
        if !p.harvest.is_empty() && p.harvest.iter().all(|(k, _)| k == "shears") {
            return vec![];
        }
        let web = self.drop_fix.get(&hash) == Some(&DropFix::Web);
        let tool = if web { Some("sword") } else if self.drop_fix.get(&hash) == Some(&DropFix::NeedShovel) { Some("shovel") } else { None };
        if let Some(out) = self.fixed_drops(hash, tool, false, false, 0, rng) {
            return out;
        }
        match p.drops[0] {
            Some(idx) => self.pick_drops(idx, rng),
            None => vec![],
        }
    }

    /// アイテムの名前から、置くブロックの番号（クリエイティブの一覧に同じ物があればそれ）。
    /// ブロック → そのアイテム（同じ名前のアイテム、無ければそのブロックを置くアイテム）
    pub fn pick_item(&self, block: u32, blocks: &crate::data::Blocks) -> Option<Stack> {
        let name = blocks.by_hash(block).map(|b| b.name.clone())?;
        let mk = |id: i16, meta: u32, rid: u32| Stack { id, meta, count: 1, block_rid: rid, nbt: None, stack_id: 0 };
        if let Some(i) = self.by_name(&name) {
            let rid = self.item_blocks.get(&(i.id, 0)).copied().unwrap_or(block);
            return Some(mk(i.id, 0, rid));
        }
        let ((id, meta), _) = self.item_blocks.iter().find(|(_, b)| blocks.by_hash(**b).is_some_and(|x| x.name == name))?;
        Some(mk(*id, *meta, self.item_block(self.name(*id), *meta)))
    }

    pub fn item_block(&self, name: &str, meta: u32) -> u32 {
        let Some(info) = self.by_name(name) else { return 0 };
        self.item_blocks.get(&(info.id, meta)).copied().unwrap_or(0)
    }
}

/// #1598「トマトなどの作物を棚に飾ると、芽・葉（植えたときのブロック）の形で見える」:
/// 行動パックの minecraft:block_placer で、自分と別の名前のブロックを置くアイテム（mc:sesame → mc:sesame_crop など）。
/// これらはブロックのアイテムではないので、保存・送る形（Items の 1 つ）に Block を付けない。
/// - Minecraft Wiki「Bedrock Edition level format/Item format」: Block は "(May not exist) What block is placed when placing a block item."
/// - BDS 1.26.70.3 で測った（ticket-ops/incident-1598・12/19）: block_placer の物を棚に置くと Items の物は Name・Count・Damage・WasPickedUp だけ。
///   石は Block 付き・小麦の種は Block なし。KDS は Block {name: mc:sesame_crop} を付けていて、クライアントは棚の上をそのブロックの形で描いた
///   （同じ Items を持つ額縁なども同じ）。replace_block_item（アイテムとブロックが同じ名前）の物は対象外
static PLACER_ONLY: std::sync::RwLock<std::collections::BTreeSet<String>> = std::sync::RwLock::new(std::collections::BTreeSet::new());

/// 行動パックを読んだときに足す（addon.rs）
pub fn add_placer_only(name: &str) {
    PLACER_ONLY.write().unwrap().insert(name.to_string());
}

pub fn is_placer_only(name: &str) -> bool {
    PLACER_ONLY.read().unwrap().contains(name)
}

/// NBT の中の物（Name を持つ Compound）から、block_placer だけの物の Block を外す（入れ物の中・入れ子も見る）。
/// 前に保存した物（Block 付き）をクライアントへ送るとき用。外したら true
pub fn strip_placer_block(v: &mut Value) -> bool {
    let set = PLACER_ONLY.read().unwrap();
    if set.is_empty() {
        return false;
    }
    fn walk(v: &mut Value, set: &std::collections::BTreeSet<String>) -> bool {
        match v {
            Value::Compound(c) => {
                let mut hit = false;
                if c.str("Name").is_some_and(|n| set.contains(n)) && c.get("Block").is_some() {
                    c.0.retain(|(k, _)| k != "Block");
                    hit = true;
                }
                for (_, x) in c.0.iter_mut() {
                    hit |= walk(x, set);
                }
                hit
            }
            Value::List(_, l) => l.iter_mut().fold(false, |h, x| walk(x, set) | h),
            _ => false,
        }
    }
    walk(v, &set)
}

/// 表（dragonfly）と違う、落とすのに要る道具（種類・段）と経験値。
/// BDS 1.26.70.3（12/22 par-loot）: 道具の種類 × 段の全部で落とし物を見て、壊すのにかかる時間（要る道具でないと 5 倍）でも確かめた。
/// 経験値は模擬プレイヤーで壊して測った（クォーツ鉱石 2〜5・スカルク 1・ほかのスカルク系 5。シルクタッチは 0）
fn props_fix(n: &str) -> (Option<(&'static str, u8)>, Option<[i32; 2]>) {
    let h = match n {
        "lantern" | "soul_lantern" | "dragon_egg" | "ender_chest" => Some(("hand", 0)),
        _ if n.ends_with("copper_lantern") || n.ends_with("copper_door") => Some(("hand", 0)),
        "furnace" | "lit_furnace" | "blast_furnace" | "lit_blast_furnace" | "smoker" | "lit_smoker" | "mud_bricks" | "mud_brick_slab" | "mud_brick_double_slab" | "mud_brick_stairs"
        | "calcite_wall" | "calcite_pillar" | "polished_calcite_wall" | "polished_calcite_brick_wall" => Some(("pickaxe", 1)),
        "snow_brick_wall" => Some(("shovel", 1)),
        _ if n.ends_with("copper_bulb") || n.ends_with("copper_chest") || n.ends_with("lightning_rod") => Some(("pickaxe", 2)),
        "respawn_anchor" | "glowingobsidian" => Some(("pickaxe", 4)),
        _ => None,
    };
    let xp = match n {
        "quartz_ore" => Some([2, 5]),
        "sculk" => Some([1, 1]),
        "sculk_catalyst" | "sculk_sensor" | "sculk_shrieker" | "calibrated_sculk_sensor" => Some([5, 5]),
        _ => None,
    };
    (h, xp)
}

/// 爆発の落とし物が 1 つずつ「1/強さ」で残る判定を何回受けるか（BDS 1.26.70.3。強さ 2 で 256 個ずつ壊した平均。12/22 par-loot）。
/// ふつうは 1 回（1/2）、鉱石・砂利などは 2 回（1/4）、作物・草・ブロックエンティティのある物は 0 回（減らない）
fn blast_decay(n: &str) -> i32 {
    match n {
        "wheat" | "carrots" | "potatoes" | "beetroot" | "pitcher_crop" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "deadbush" | "resin_clump" | "netherreactor" => 0,
        "redstone_ore" | "lit_redstone_ore" | "deepslate_redstone_ore" | "lit_deepslate_redstone_ore" => 1,
        "glowstone" | "gravel" | "snow" | "gilded_blackstone" | "amethyst_cluster" | "twisting_vines" | "weeping_vines" => 2,
        _ if n.ends_with("_ore") => 2,
        // 頭と棚はブロックエンティティがあっても減る
        _ if n.ends_with("_head") || n.ends_with("_skull") || n.ends_with("_shelf") => 1,
        _ if crate::game::redstone::kind::has_be(n) => 0,
        _ => 1,
    }
}

/// エンチャントにシルクタッチ（id 16）があるか。
pub fn has_silk_touch(nbt: &Compound) -> bool {
    match nbt.get("ench") {
        Some(Value::List(_, l)) => l.iter().any(|e| matches!(e, Value::Compound(c) if c.int("id") == Some(16))),
        _ => false,
    }
}

#[cfg(test)]
mod made_nbt_tests {
    use super::*;

    /// 作業台で作った花火・花火の星・旗の中の情報が、クリエイティブの同じ物（BDS が送る形のまま）と型まで同じ（12/25 #1640）
    #[test]
    fn same_as_creative() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mut seen = vec![];
        for what in ["minecraft:firework_rocket", "minecraft:firework_star", "minecraft:banner"] {
            let id = t.by_name(what).unwrap().id;
            let all: Vec<&Stack> = t.creative.values().filter(|s| s.id == id).collect();
            let mut n = 0;
            for r in t.recipes.values() {
                for o in r.outputs.iter().filter(|o| o.id == id) {
                    let x = o.nbt.as_ref().unwrap_or_else(|| panic!("{} に中の情報が無い", r.id));
                    assert!(all.iter().any(|c| c.meta == o.meta && c.nbt.as_ref() == Some(x)), "{} {x:?}", r.id);
                    n += 1;
                }
            }
            seen.push(n);
        }
        assert_eq!(seen, [21, 20, 16]);
    }

    /// 中の情報の無い品（前の版が作った物）は補い、有る品・ほかの品は変えない
    #[test]
    fn fills_only_missing() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mk = |n: &str, meta: u32, nbt: Option<Compound>| Stack { id: t.by_name(n).unwrap().id, meta, count: 1, block_rid: 0, nbt, stack_id: 0 };
        let fill = |n: &str, meta: u32, nbt: Option<Compound>| {
            let mut s = mk(n, meta, nbt);
            t.fill_made(&mut s, n);
            s.nbt
        };
        let flight = |n: &Option<Compound>| n.as_ref().and_then(|n| n.compound("Fireworks")).and_then(|f| f.int("Flight"));
        let plain = fill("minecraft:firework_rocket", 0, None);
        assert_eq!(flight(&plain), Some(1));
        assert!(matches!(plain.unwrap().compound("Fireworks").unwrap().get("Explosions"), Some(Value::List(_, l)) if l.is_empty()));
        let long = Some(Compound::new().with("Fireworks", Value::Compound(Compound::new().with("Explosions", Value::List(10, vec![])).with("Flight", Value::Byte(3)))));
        assert_eq!(fill("minecraft:firework_rocket", 0, long.clone()), long);
        // 名前だけ付けた花火は、名前を残して補う
        let named = fill("minecraft:firework_rocket", 0, Some(Compound::new().with("RepairCost", Value::Int(1))));
        assert_eq!((flight(&named), named.unwrap().int("RepairCost")), (Some(1), Some(1)));
        // 星は meta の色
        let star = fill("minecraft:firework_star", 4, None).unwrap();
        assert_eq!(star.compound("FireworksItem").unwrap().get("FireworkColor"), Some(&Value::ByteArray(vec![4])));
        assert!(star.int("customColor").is_some());
        // 旗: 普通の旗は Type 0、不吉な旗（1）はそのまま
        assert_eq!(fill("minecraft:banner", 11, None).unwrap().int("Type"), Some(0));
        assert_eq!(fill("minecraft:banner", 15, Some(Compound::new().with("Type", Value::Int(1)))).unwrap().int("Type"), Some(1));
        assert_eq!(fill("minecraft:stone", 0, None), None);
        assert_eq!(fill("minecraft:firework_rocket", 7, None), None);
    }
}

#[cfg(test)]
mod drop_names {
    use super::*;

    /// ブロックが落とす物の表の名前が、全部アイテム表にある（無い名前は pick_drops で黙って飛ばされる）
    #[test]
    fn drop_names_resolve() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mut bad = std::collections::BTreeSet::new();
        for table in &t.drop_table {
            for o in table {
                for (name, _, _) in &o.0 {
                    if t.by_name(name).is_none() {
                        bad.insert(name.clone());
                    }
                }
            }
        }
        assert!(bad.is_empty(), "アイテム表に無い名前: {bad:?}");
    }
    /// #1598: 棚の Items の中の block_placer だけの物から Block を外す（石の Block・空の枠はそのまま）
    #[test]
    fn strip_placer_block_shelf() {
        add_placer_only("mc:test_sesame_1598");
        let item = |name: &str, blk: Option<&str>| {
            let mut c = Compound::new();
            c.insert("Count", Value::Byte(1));
            c.insert("Name", Value::String(name.into()));
            if let Some(b) = blk {
                c.insert("Block", Value::Compound(Compound::new().with("name", Value::String(b.into()))));
            }
            Value::Compound(c)
        };
        let mut be = Compound::new();
        be.insert("id", Value::String("Shelf".into()));
        be.insert("Items", Value::List(10, vec![item("mc:test_sesame_1598", Some("mc:test_sesame_crop")), item("minecraft:stone", Some("minecraft:stone")), item("", None)]));
        let mut v = Value::Compound(be);
        assert!(strip_placer_block(&mut v));
        let Value::Compound(be) = &v else { panic!() };
        let Some(Value::List(_, l)) = be.get("Items") else { panic!() };
        let has_block = |i: usize| matches!(&l[i], Value::Compound(c) if c.get("Block").is_some());
        assert!(!has_block(0));
        assert!(has_block(1));
        assert!(!strip_placer_block(&mut v));
    }
    /// 1588: ドロッパー・ディスペンサー・ピストンのアイテムのブロックは向き 0（BDS 1.26.70.3 の /give・ピックで測った番号）。
    /// クリエイティブの一覧の物（見本の向き）はそのまま
    #[test]
    fn item_block_dropper_facing_zero() {
        let t = Tables::load(&crate::data::vanilla_items());
        assert_eq!(t.item_block("minecraft:dropper", 0), 894753366);
        assert_eq!(t.item_block("minecraft:dispenser", 0) as i32, crate::data::network_block_hash("minecraft:dispenser", &{
            let mut c = Compound::new();
            c.insert("facing_direction", Value::Int(0));
            c.insert("triggered_bit", Value::Byte(0));
            c
        }) as i32);
        let b = crate::data::Blocks::load();
        for n in ["minecraft:dropper", "minecraft:dispenser", "minecraft:piston", "minecraft:sticky_piston"] {
            let st = b.by_hash(t.item_block(n, 0)).expect(n);
            assert_eq!(st.name, n);
            assert_eq!(st.states.int("facing_direction"), Some(0), "{n}");
        }
        let dropper = t.by_name("minecraft:dropper").unwrap().id;
        assert!(t.creative.values().any(|c| c.id == dropper && c.block_rid as i32 == -1277280225));
    }
    /// 砂利: 幸運 III なら必ず火打石（BDS・wiki: 10%・14%・25%・100%）
    #[test]
    fn gravel_fortune_flint() {
        let t = Tables::load(&crate::data::vanilla_items());
        let b = crate::data::Blocks::load();
        let mut rng = Rng(11);
        let g = b.default_of("minecraft:gravel").unwrap().network_hash;
        let mut sh = Stack { id: t.by_name("minecraft:netherite_shovel").unwrap().id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 };
        crate::game::enchant::set_list(&mut sh, &[(18, 3)]);
        for _ in 0..200 {
            let d = t.drops_for(g, Some(&sh), &mut rng).0;
            assert_eq!(d.iter().map(|s| t.name(s.id)).collect::<Vec<_>>(), vec!["minecraft:flint"]);
        }
    }

    #[test]
    fn drops_that_differ_from_the_table() {
        let t = Tables::load(&crate::data::vanilla_items());
        let b = crate::data::Blocks::load();
        let mut rng = Rng(7);
        let hash = |name: &str| b.default_of(name).unwrap().network_hash;
        let tool = |name: &str| {
            let i = t.by_name(name).unwrap();
            Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }
        };
        let names = |v: &[Stack]| v.iter().map(|s| (t.name(s.id).to_string(), s.count)).collect::<Vec<_>>();
        // 強化された深層岩は何も落とさない（BDS）
        assert!(t.drops_for(hash("minecraft:reinforced_deepslate"), Some(&tool("minecraft:netherite_pickaxe")), &mut rng).0.is_empty());
        // アメジストの塊: ツルハシ 4・素手 2
        assert_eq!(names(&t.drops_for(hash("minecraft:amethyst_cluster"), Some(&tool("minecraft:iron_pickaxe")), &mut rng).0), vec![("minecraft:amethyst_shard".to_string(), 4)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:amethyst_cluster"), None, &mut rng).0), vec![("minecraft:amethyst_shard".to_string(), 2)]);
        // クモの巣: 剣で糸・素手は無し・ハサミで巣
        assert_eq!(names(&t.drops_for(hash("minecraft:web"), Some(&tool("minecraft:iron_sword")), &mut rng).0), vec![("minecraft:string".to_string(), 1)]);
        assert!(t.drops_for(hash("minecraft:web"), None, &mut rng).0.is_empty());
        assert_eq!(names(&t.drops_for(hash("minecraft:web"), Some(&tool("minecraft:shears")), &mut rng).0), vec![("minecraft:web".to_string(), 1)]);
        // ハサミ・シルクタッチの落とし物（BDS 1.26.70.3 を実際に壊して測った。12/14 tools/use-cmp/shears）
        let silk = {
            let mut st = tool("minecraft:diamond_pickaxe");
            let mut c = Compound::new();
            let mut e = Compound::new();
            e.insert("id", Value::Short(16));
            e.insert("lvl", Value::Short(1));
            c.insert("ench", Value::List(10, vec![Value::Compound(e)]));
            st.nbt = Some(c);
            st
        };
        assert_eq!(names(&t.drops_for(hash("minecraft:tall_grass"), Some(&tool("minecraft:shears")), &mut rng).0), vec![("minecraft:short_grass".to_string(), 2)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:large_fern"), Some(&tool("minecraft:shears")), &mut rng).0), vec![("minecraft:fern".to_string(), 2)]);
        // 草はシルクタッチでも素手と同じ種（12.5%）
        let n = (0..800).filter(|_| {
            let d = names(&t.drops_for(hash("minecraft:tall_grass"), Some(&silk), &mut rng).0);
            assert!(d.is_empty() || d == vec![("minecraft:wheat_seeds".to_string(), 1)]);
            !d.is_empty()
        }).count();
        assert!((60..145).contains(&n), "種 {n}");
        // 12/22 par-loot で測った物: ランタンは素手でも・かまどは素手では落ちない・銅のランプは石のツルハシから
        assert_eq!(t.drops_for(hash("minecraft:lantern"), None, &mut rng).0.len(), 1);
        assert_eq!(t.drops_for(hash("minecraft:copper_door"), None, &mut rng).0.len(), 1);
        assert!(t.drops_for(hash("minecraft:furnace"), None, &mut rng).0.is_empty());
        assert_eq!(t.drops_for(hash("minecraft:furnace"), Some(&tool("minecraft:wooden_pickaxe")), &mut rng).0.len(), 1);
        assert!(t.drops_for(hash("minecraft:copper_bulb"), Some(&tool("minecraft:wooden_pickaxe")), &mut rng).0.is_empty());
        assert_eq!(t.drops_for(hash("minecraft:copper_bulb"), Some(&tool("minecraft:stone_pickaxe")), &mut rng).0.len(), 1);
        assert_eq!(names(&t.drops_for(hash("minecraft:ender_chest"), None, &mut rng).0), vec![("minecraft:obsidian".to_string(), 8)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:tube_coral_wall_fan"), Some(&silk), &mut rng).0), vec![("minecraft:tube_coral_fan".to_string(), 1)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:wall_sign"), Some(&silk), &mut rng).0), vec![("minecraft:oak_sign".to_string(), 1)]);
        assert!(t.drops_for(hash("minecraft:snow"), Some(&silk), &mut rng).0.is_empty());
        // 爆発: 1 個ずつ減る（ダイヤは 2 回・チェストは減らない・小麦の種も減らない）
        let boom = |n: &str, rng: &mut Rng| (0..2000).map(|_| t.drops_explosion(hash(n), n, Some(2.0), rng).iter().map(|s| s.count as i32).sum::<i32>()).sum::<i32>();
        assert!((900..1100).contains(&boom("minecraft:stone", &mut rng)));
        assert!((420..580).contains(&boom("minecraft:diamond_ore", &mut rng)));
        assert_eq!(boom("minecraft:chest", &mut rng), 2000);
        assert_eq!(boom("minecraft:wheat", &mut rng), 2000);
        assert_eq!(names(&t.drops_for(hash("minecraft:tall_dry_grass"), Some(&silk), &mut rng).0), vec![("minecraft:tall_dry_grass".to_string(), 1)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:sculk"), Some(&silk), &mut rng).0), vec![("minecraft:sculk".to_string(), 1)]);
        assert_eq!(names(&t.drops_for(hash("minecraft:infested_stone"), Some(&silk), &mut rng).0), vec![("minecraft:stone".to_string(), 1)]);
        assert!(t.drops_for(hash("minecraft:web"), Some(&silk), &mut rng).0.is_empty());
        assert!(t.drops_for(hash("minecraft:snow"), None, &mut rng).0.is_empty());
        // 実の無いスイートベリーは何も落とさない・育っていないピッチャー植物はさや
        assert!(t.drops_for(hash("minecraft:sweet_berry_bush"), None, &mut rng).0.is_empty());
        assert_eq!(names(&t.drops_for(hash("minecraft:pitcher_crop"), None, &mut rng).0), vec![("minecraft:pitcher_pod".to_string(), 1)]);
        // キノコブロックは 0〜2 個（平均 1/3）
        let n: i32 = (0..900).map(|_| t.drops_for(hash("minecraft:red_mushroom_block"), None, &mut rng).0.iter().map(|s| s.count as i32).sum::<i32>()).sum();
        assert!((200..400).contains(&n), "キノコ {n}");
        // destroy（道具の条件を見ない）: 石は落ちる・ツタは落ちない・クモの巣は糸
        assert_eq!(names(&t.drops_with_right_tool(hash("minecraft:stone"), &mut rng)), vec![("minecraft:cobblestone".to_string(), 1)]);
        assert!(t.drops_with_right_tool(hash("minecraft:vine"), &mut rng).is_empty());
        assert_eq!(names(&t.drops_with_right_tool(hash("minecraft:web"), &mut rng)), vec![("minecraft:string".to_string(), 1)]);
    }
}

/// ピストンの頭（piston_arm_collision）の当たりの箱。表（dragonfly）には箱が無く、モブ・物が頭を抜けて落ちていた。
/// BDS 1.26.70.3: 上向きのピストンの上の牛は頭の上（+1）に乗ったまま。形は板 4/16 と棒 4/16 角（Java と同じ形の推測）
fn arm_boxes(b: &serde_json::Value) -> Vec<[f32; 6]> {
    let n = b["name"].as_str().unwrap_or("");
    if n != "minecraft:piston_arm_collision" && n != "minecraft:sticky_piston_arm_collision" {
        return vec![];
    }
    let f = b["states"].as_array().into_iter().flatten().find(|x| x["k"] == "facing_direction").and_then(|x| x["v"].as_i64()).unwrap_or(1);
    // 向き（facing_direction）→ 軸と正負: 0 下・1 上・2 +z・3 -z・4 +x・5 -x
    let (ax, pos) = match f {
        0 => (1, false),
        1 => (1, true),
        2 => (2, true),
        3 => (2, false),
        4 => (0, true),
        _ => (0, false),
    };
    let mut plate = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let mut rod = [0.375, 0.375, 0.375, 0.625, 0.625, 0.625];
    if pos {
        plate[ax] = 0.75;
        rod[ax] = 0.0;
        rod[ax + 3] = 0.75;
    } else {
        plate[ax + 3] = 0.25;
        rod[ax] = 0.25;
        rod[ax + 3] = 1.0;
    }
    vec![plate, rod]
}

#[cfg(test)]
mod nested_dp_tests {
    use super::*;
    use crate::proto::io::Writer;

    /// #0116: シュルカーボックスの中の品の karo_dp も送らない
    #[test]
    fn nested_karo_dp_not_sent() {
        let big = "x".repeat(100_000);
        let inner = Compound::new()
            .with("Name", Value::String("mc:backpack".into()))
            .with("tag", Value::Compound(Compound::new().with("karo_dp", Value::String(big.clone())).with("display", Value::Compound(Compound::new()))));
        let items = Value::List(10, (0..24).map(|_| Value::Compound(inner.clone())).collect());
        let top = Compound::new().with("Items", items).with("karo_dp", Value::String(big));
        let mut w = Writer::new();
        write_extra(&mut w, &Some(top), false);
        let out = w.into_inner();
        assert!(out.len() < 5_000, "送る大きさ {}", out.len());
        assert!(!out.windows(7).any(|x| x == b"karo_dp"));
        assert!(out.windows(11).any(|x| x == b"mc:backpack"));
    }

    /// 12/21: 箱（ブロックエンティティ）の Items の品の動的プロパティは送らない。品の名前・数・ほかの tag は残す
    #[test]
    fn block_entity_items_dp_not_sent() {
        let big = "x".repeat(100_000);
        let inner = Compound::new()
            .with("Name", Value::String("mc:backpack".into()))
            .with("Count", Value::Byte(1))
            .with("tag", Value::Compound(Compound::new().with("karo_dp", Value::String(big.clone())).with(super::super::item_dp::BDS_KEY, Value::String(big.clone())).with("display", Value::Compound(Compound::new().with("Name", Value::String("かばん".into()))))));
        let be = Value::Compound(Compound::new().with("id", Value::String("Chest".into())).with("Items", Value::List(10, (0..24).map(|_| Value::Compound(inner.clone())).collect())));
        let Value::Compound(c) = strip_dp_for_client(&be) else { panic!("箱が Compound でない") };
        let out = crate::proto::nbt::to_bytes(crate::proto::nbt::Enc::Network, &c);
        assert!(out.len() < 5_000, "送る大きさ {}", out.len());
        assert!(!out.windows(7).any(|x| x == b"karo_dp"));
        assert!(out.windows(11).any(|x| x == b"mc:backpack"));
        assert!("かばん".as_bytes().len() > 0 && out.windows("かばん".len()).any(|x| x == "かばん".as_bytes()));
    }
}
