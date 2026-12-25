//! 自然に湧く・消える。
//! 湧き方は BDS の spawn_rules（地上/地下・明るさ・難しさ・重み・群れ・足元のブロック・高さ）。
//! 上限は Bedrock の population control（プレイヤーのまわり 9×9 チャンクで 敵 地上 8/洞窟 16・動物 地上 4。Minecraft Wiki「Mob spawning」）。
//! 場所はプレイヤーから 24〜44 ブロック（simulation distance 4 のとき）。
//! バイオーム: チャンクの Data3D（ワールドの記録）からその場所のバイオームの番号を読み、data/vanilla/<版>/biomes.json
//! （tools/biomes-from-bp.py。BDS の biomes/*.biome.json の minecraft:tags）でタグを引く。
//! Data3D の無いチャンク・番号の分からないバイオームは「monster」「animal」「overworld」のタグがあるとみなす。
//! 行動パックの spawn_rules（独自モブ）も同じ形に直して同じ処理で湧かせる（from_bp。条件は下の Cond）。
//! 密度（density_limit）は同じ種類の数を、プレイヤーのまわり 9×9 チャンクで地上・洞窟に分けて数える。
//! 光: light.rs（ブロックの光・空の光をサブチャンクごとに計算して覚える）。空の光から時刻と雨の分（sky_level）を引く。
//! 敵（population monster）はブロックの光 0 のときだけ・明るさ（空とブロックの大きいほう）は spawn_rules の brightness_filter（ゾンビなど 0〜7）。

use super::physics::Terrain;
use crate::game::session::Shared;
use serde_json::Value;

/// 湧く床か（足元の下のブロック。自然に湧くときだけ。歩く道探しの path::walkable は変えない）。
/// BDS 1.26.70.3 で暗い部屋（中 7×7×3）の床だけを変えて 10 分ずつ数えた（12/14。gtj2 の bot・tools なし）:
/// 湧いた: 石・上付きハーフ・氷・氷塊・青氷・雪のブロック・雪（1 段。石の上）・ソウルサンド・ソウルソイル・耕地・泥・スライム・
///   ハチミツブロック・オブザーバー・レッドストーンブロック・作業台・黒曜石。
/// 湧かない: カーペット（コケも）・下付きハーフ・階段（逆さも）・ガラス（色付き・遮光・板ガラス）・葉（5 種）・バリア・岩盤・土の道・
///   ホッパー・チェスト・足場・柵・塀・マングローブの根・銅の格子・エンチャントテーブル・トラップドア（下付き）。
/// 光を通すか（diffuse）でも箱の高さでも分けられない（遮光ガラス・岩盤は不透明でも湧かない、スライムは透けても湧く、
/// 耕地・泥は低くても湧くが土の道は湧かない）ので、
/// 「上の面が固い」＋湧かない名前の表にする。カーペットは足のマスに箱があるので、もともと path::walkable で外れる
pub fn floor_ok(t: &mut Terrain, sh: &Shared, below: [i32; 3]) -> bool {
    let h = t.block(sh, below);
    !no_floor(sh).contains(&h) && !no_feet(sh, t.block(sh, [below[0], below[1] + 1, below[2]]))
}

/// 足のマスにあると湧かないブロックか（体はすり抜ける物）。BDS 1.26.70.3（12/25・KaroHead16・KaroHead16c。同じ部屋で 5000 tick）:
/// 0 体 = 感圧板・床のボタン・レッドストーンの線・レール・パワードレール・レバー・立て看板・リピーター。
/// 何も無い床と同じように湧く = 糸・草・花・枯れ木・クモの巣
fn no_feet(sh: &Shared, h: u32) -> bool {
    static S: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    S.get_or_init(|| sh.blocks.states.iter().filter(|st| st.name.strip_prefix("minecraft:").is_some_and(no_feet_name)).map(|st| st.network_hash).collect()).contains(&h)
}

fn no_feet_name(n: &str) -> bool {
    n.ends_with("_pressure_plate")
        || n.ends_with("_button")
        || n.ends_with("standing_sign")
        || n.ends_with("_repeater")
        || n.ends_with("_comparator")
        || matches!(n, "rail" | "golden_rail" | "detector_rail" | "activator_rail" | "lever" | "redstone_wire")
}

/// 雪の層なら、その上にモブが立つ高さ（マスの底から。1 枚は 0・2 枚は 0.125 … 8 枚は 0.875。Terrain::walk_boxes）
pub fn snow_top(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Option<f32> {
    let h = t.block(sh, p);
    sh.tables.blocks.get(&h)?.snow.map(|n| n.min(7) as f32 * 0.125)
}

/// 湧く所の足のマス p に立てるか（頭まで tall マスが空き・下に立てる・水の中でない）。立てるなら、マスの底からの高さ。
/// 足のマスの雪の層は、どの高さでも空と同じに見て、その上面へ出す。
/// BDS 1.26.70.3（12/24・KaroSnw2。同じ広さの床に雪を 0・1・2・4・8 枚）で湧いた数は、夜の石の床 36・30・43・37・24、昼の草の床 52・39・34・31・54、
/// 出た高さは 0・0・0.125・0.375・0.875。じゅうたんの床は 1・0 で、湧かない。
/// 前は、雪のマスに当たりの箱があるので「立てない」と見て、雪の積もった地面に何も湧かなかった
pub fn stand(t: &mut Terrain, sh: &Shared, p: [i32; 3], tall: i32) -> Option<f32> {
    if super::path::walkable(t, sh, p, tall, true) {
        return Some(0.0);
    }
    let up = snow_top(t, sh, p)?;
    // 雪に持ち上がった分、頭の 1 つ上も空いていること
    let clear = (1..=tall).all(|dy| t.passable(sh, [p[0], p[1] + dy, p[2]]));
    (clear && t.standable(sh, [p[0], p[1] - 1, p[2]])).then_some(up)
}

/// 自然に湧く床の足のマス p。stand より天井がゆるく、頭のマスの上のほうだけをふさぐ物（上付きのトラップドア・上付きハーフ）の下も候補にする。
/// 体が入るかは、選んだあとに roomy で種類ごとに見る。
/// BDS 1.26.70.3（12/25・KaroCeil。暗い屋根の下・3400 tick）で湧いた種類:
///   天井 2.0（石・下付きトラップドア）= クリーパー・ゾンビ・スケルトン・クモほか（エンダーマンは出ない）／
///   1.8125（上付きトラップドア）= クリーパー・クモ・コウモリだけ／1.5（上付きハーフ）= クモだけ／1.0（石）= 無し／
///   足のマスに雪 2 枚で天井 2.0 = 2.0 と同じ種類（雪で持ち上がる分は見ていない）
/// （minecraft.wiki の Creeper farming には「統合版ではトラップドアの天井は効かない」とあるが、測ると効く）
pub fn floor_at(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Option<f32> {
    if let Some(up) = stand(t, sh, p, 2) {
        return Some(up);
    }
    let head = [p[0], p[1] + 1, p[2]];
    if !t.boxes(sh, head).iter().all(|b| b[1] > 0.0) || t.is_water(sh, p) || t.is_water(sh, head) || !t.standable(sh, [p[0], p[1] - 1, p[2]]) {
        return None;
    }
    if t.passable(sh, p) { Some(0.0) } else { snow_top(t, sh, p) }
}

/// 体が入るか: ブロックの真ん中に立てた体の箱に、当たるブロックが無いこと
/// （minecraft.wiki Mob_spawning の Bedrock: "The bounding box of the mob must not intersect any solid blocks"）。
/// 選んだあとで見る（入らなければその回は湧かない）。12/23 BDS 1.26.70.3 で、でこぼこの床ではクモ（重みはゾンビと同じ）が
/// ゾンビの 1/6、玄武岩の三角州のマグマキューブ（重みはストライダーの 5 倍）が 50 秒に 10 群れだけだった。
/// 箱は実体の JSON の components の箱（グループの箱が付く前）: マグマキューブ・スライムは 2.08、ホグリンは 0.6。
/// up: 足のマスの床からの高さ（雪の層の上に出るとき。stand）。まわりの雪の層は、それより高いときだけ当たる
pub fn roomy(t: &mut Terrain, sh: &Shared, d: &super::defs::MobDef, p: [i32; 3], up: f32) -> bool {
    let (w, h) = match d.id.as_str() {
        "minecraft:magma_cube" | "minecraft:slime" => (2.08, 2.08),
        "minecraft:hoglin" => (0.6, 1.9),
        _ => (d.width, d.height),
    };
    // 雪が 3 枚までなら持ち上がる分は見ない（BDS: 雪 2 枚・天井 2.0 に 1.9 のゾンビが湧く）。厚い雪で天井に埋まらないようにするのは推測
    let top = if up < 0.5 { h } else { h + up };
    let half = w / 2.0;
    let (lo, hi) = (0.5 - half, 0.5 + half);
    let (a, b) = (lo.floor() as i32, hi.ceil() as i32 - 1);
    (0..top.ceil() as i32).all(|dy| {
        (a..=b).all(|dx| {
            (a..=b).all(|dz| {
                let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                if snow_top(t, sh, q).is_some_and(|s| dy as f32 + s <= up + 1e-3) {
                    return true;
                }
                let (x, y, z) = (dx as f32, dy as f32, dz as f32);
                let thin = if dy > 0 { thin_boxes(sh, t.block(sh, q)) } else { &[] };
                t.boxes(sh, q).iter().chain(thin).all(|c| {
                    x + c[0] >= hi - 1e-3 || x + c[3] <= lo + 1e-3 || z + c[2] >= hi - 1e-3 || z + c[5] <= lo + 1e-3 || y + c[1] >= top - 1e-3 || y + c[4] <= 1e-3
                })
            })
        })
    })
}

/// 体はすり抜けるのに、湧く所では体に当たる物の形（天井・壁に付けたボタン）。
/// BDS 1.26.70.3（12/25・KaroTrap1545 と KaroHead16）: 高さ 2 の部屋の天井に木のボタンを並べると、出るのはクリーパー・クモ（ゾンビ・スケルトン・ウィッチ・エンダーマンは 0。
/// 押したボタンは薄いのでゾンビも出る）。前の KDS は、当たりの箱が無いので空と同じに見ていた（#1545）
fn thin_boxes(sh: &Shared, h: u32) -> &'static [[f32; 6]] {
    static S: std::sync::OnceLock<std::collections::HashMap<u32, [[f32; 6]; 1]>> = std::sync::OnceLock::new();
    let all = S.get_or_init(|| sh.blocks.states.iter().filter_map(|st| Some((st.network_hash, [button_box(st)?]))).collect());
    all.get(&h).map_or(&[], |b| b)
}

/// ボタンの箱（minecraft.wiki の Button: 幅 6/16・高さ 4/16・厚さ 2/16、押すと 1/16）
fn button_box(st: &crate::data::BlockState) -> Option<[f32; 6]> {
    if !st.name.ends_with("_button") {
        return None;
    }
    let t = if st.states.int("button_pressed_bit") == Some(1) { 0.0625 } else { 0.125 };
    let (a, b, c, d) = (0.3125, 0.6875, 0.375, 0.625);
    // facing_direction: 0 = 天井・1 = 床・2 = 南の壁に付いて北向き・3 = 北の壁・4 = 東の壁・5 = 西の壁
    Some(match st.states.int("facing_direction")? {
        0 => [a, 1.0 - t, c, b, 1.0, d],
        1 => [a, 0.0, c, b, t, d],
        2 => [a, c, 1.0 - t, b, d, 1.0],
        3 => [a, c, 0.0, b, d, t],
        4 => [1.0 - t, c, a, 1.0, d, b],
        _ => [0.0, c, a, t, d, b],
    })
}

/// 湧かない床のブロック（状態ごとの番号）。上の面が固くないもの（下付きハーフ・葉・ハチミツ・チェストなど）と、湧かない名前（no_floor_name）
fn no_floor(sh: &Shared) -> &'static std::collections::HashSet<u32> {
    static S: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    S.get_or_init(|| no_floor_set(&sh.blocks, &sh.tables))
}

fn no_floor_set(blocks: &crate::data::Blocks, tables: &crate::game::items::Tables) -> std::collections::HashSet<u32> {
    blocks
        .states
        .iter()
        .filter(|st| {
            let n = st.name.strip_prefix("minecraft:").unwrap_or(&st.name);
            // 表に無いブロック（アドオンの独自ブロック）は今までどおり湧ける
            let solid_top = tables.blocks.get(&st.network_hash).is_none_or(|b| b.solid[1]);
            (st.name.starts_with("minecraft:") && !solid_top && !floor_anyway(n)) || no_floor_name(n)
        })
        .map(|st| st.network_hash)
        .collect()
}

/// 上の面が固くない（表の solid）のに湧く床（BDS 1.26.70.3 で湧いた: ハチミツブロック）
fn floor_anyway(n: &str) -> bool {
    n == "honey_block"
}

/// 上の面が固くても湧かない床（短い名前。BDS 1.26.70.3 で試した物と、その仲間）
pub fn no_floor_name(n: &str) -> bool {
    n.contains("glass") // ガラス・色付き・遮光・板ガラス
        || n.ends_with("leaves")
        || n.ends_with("_stairs")
        || n.contains("fence") // 柵・柵のゲート
        || n.ends_with("_wall") // 塀
        || n.contains("copper_grate") // 銅の格子（錆び・蝋引きも）
        || matches!(n, "barrier" | "bedrock" | "grass_path" | "dirt_path" | "hopper" | "scaffolding" | "mangrove_roots")
}

/// biome_filter（has_biome_tag の木。all_of / any_of / none_of）
#[derive(Clone, Debug)]
pub enum BiomeFilter {
    Tag(String, bool),
    All(Vec<BiomeFilter>),
    Any(Vec<BiomeFilter>),
    /// 分からない条件（通す）
    Pass,
}

impl BiomeFilter {
    pub fn parse(v: &Value) -> Self {
        if let Some(a) = v.as_array() {
            return BiomeFilter::All(a.iter().map(Self::parse).collect());
        }
        let list = |k: &str| {
            v.get(k).map(|x| match x.as_array() {
                Some(a) => a.iter().map(Self::parse).collect(),
                None => vec![Self::parse(x)],
            })
        };
        if let Some(l) = list("all_of").or_else(|| list("AND")) {
            return BiomeFilter::All(l);
        }
        if let Some(l) = list("any_of").or_else(|| list("OR")) {
            return BiomeFilter::Any(l);
        }
        if let Some(l) = list("none_of") {
            return BiomeFilter::All(
                l.into_iter()
                    .map(|f| match f {
                        BiomeFilter::Tag(t, want) => BiomeFilter::Tag(t, !want),
                        other => other,
                    })
                    .collect(),
            );
        }
        match v.get("test").and_then(|x| x.as_str()) {
            Some("has_biome_tag") => {
                let op = v.get("operator").and_then(|x| x.as_str()).unwrap_or("==");
                let want = !matches!(op, "!=" | "not" | "<>");
                BiomeFilter::Tag(v.get("value").and_then(|x| x.as_str()).unwrap_or("").to_string(), want)
            }
            // 雪が積もる所（ウサギの is_snow_covered）: 凍ったバイオームで代える
            Some("is_snow_covered") => BiomeFilter::Tag("frozen".into(), true),
            _ => BiomeFilter::Pass,
        }
    }
    pub fn eval(&self, has: &dyn Fn(&str) -> bool) -> bool {
        match self {
            BiomeFilter::Tag(t, want) => has(t) == *want,
            BiomeFilter::All(l) => l.iter().all(|f| f.eval(has)),
            BiomeFilter::Any(l) => l.is_empty() || l.iter().any(|f| f.eval(has)),
            BiomeFilter::Pass => true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cond {
    pub surface: bool,
    pub underground: bool,
    /// 水の中に湧く（spawns_underwater）
    pub water: bool,
    pub light: Option<(i32, i32)>,
    pub difficulty: Option<(i32, i32)>,
    pub weight: u32,
    pub herd: (i32, i32),
    pub on: Vec<String>,
    pub tags: Vec<(String, bool)>,
    /// 行動パックの biome_filter（そのままの木）
    pub biome: Option<BiomeFilter>,
    /// 置けないブロック（spawns_on_block_prevented_filter）
    pub not_on: Vec<String>,
    pub y: Option<(i32, i32)>,
    /// 同じ種類の数の上限（地上・洞窟。-1 = なし）
    pub density: (i32, i32),
    /// プレイヤーからの距離（distance_filter）
    pub distance: Option<(f32, f32)>,
    /// 群れの出来事（herd の event・event_skip_count: 何体めから。entity_born = 子供）
    pub born_after: Option<i32>,
    /// ほかの種類に替わる割合（permute_type: ゾンビの 5〜9% はゾンビ村人）。(重み, 種類)
    pub permute: Vec<(u32, Option<String>)>,
}

#[derive(Clone, Debug)]
pub struct Rules {
    pub population: String,
    pub conds: Vec<Cond>,
}

fn diff(s: &str) -> i32 {
    match s {
        "peaceful" => 0,
        "easy" => 1,
        "normal" => 2,
        _ => 3,
    }
}

impl Rules {
    pub fn parse(v: &Value) -> Self {
        // 地上で自然に湧くモブは元の JSON から（biome_filter の木・置けないブロック・人からの距離もそのまま効く）
        if let Some(raw) = v.get("raw").filter(|r| r.get("description").and_then(|d| d.get("identifier")).and_then(|x| x.as_str()).is_some_and(|id| NATURAL.contains(&id))) {
            if let Some((_, r)) = Self::from_rules(raw) {
                return r;
            }
        }
        let pair = |x: Option<&Value>| x.and_then(|a| a.as_array()).map(|a| (a[0].as_i64().unwrap_or(0) as i32, a[1].as_i64().unwrap_or(0) as i32));
        let conds = v
            .get("conditions")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .map(|c| Cond {
                surface: c.get("surface").and_then(|x| x.as_bool()).unwrap_or(false),
                underground: c.get("underground").and_then(|x| x.as_bool()).unwrap_or(false),
                water: c.get("water").and_then(|x| x.as_bool()).unwrap_or(false),
                biome: None,
                not_on: vec![],
                density: pair(c.get("density")).unwrap_or((-1, -1)),
                distance: None,
                born_after: None,
                permute: vec![],
                light: pair(c.get("light")),
                difficulty: c.get("difficulty").and_then(|x| x.as_array()).map(|a| (diff(a[0].as_str().unwrap_or("")), diff(a[1].as_str().unwrap_or("")))),
                weight: c.get("weight").and_then(|x| x.as_u64()).unwrap_or(0) as u32,
                herd: pair(c.get("herd")).unwrap_or((1, 1)),
                on: c.get("on").and_then(|x| x.as_array()).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(),
                tags: c
                    .get("tags")
                    .and_then(|x| x.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|t| Some((t.get(0)?.as_str()?.to_string(), t.get(1)?.as_bool()?)))
                    .collect(),
                y: pair(c.get("y")),
            })
            .collect();
        Rules { population: v.get("population").and_then(|x| x.as_str()).unwrap_or("").to_string(), conds }
    }

    /// 行動パックの spawn_rules（minecraft:spawn_rules の JSON）から。(identifier, 表)
    pub fn from_bp(j: &Value) -> Option<(String, Self)> {
        Self::from_rules(j.get("minecraft:spawn_rules")?)
    }

    fn from_rules(s: &Value) -> Option<(String, Self)> {
        let id = s.get("description")?.get("identifier")?.as_str()?.to_string();
        let population = s.get("description").and_then(|d| d.get("population_control")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let num = |v: Option<&Value>, k: &str, d: f64| v.and_then(|x| x.get(k)).and_then(|x| x.as_f64()).unwrap_or(d);
        let blocks = |v: Option<&Value>| -> Vec<String> {
            let one = |x: &Value| x.as_str().map(String::from).or_else(|| x.get("name").and_then(|n| n.as_str()).map(String::from));
            let mut l: Vec<String> = match v {
                Some(Value::Array(a)) => a.iter().filter_map(one).collect(),
                Some(x) => one(x).into_iter().collect(),
                None => vec![],
            };
            for n in l.iter_mut() {
                if !n.contains(':') {
                    *n = format!("minecraft:{n}");
                }
                // ウサギの表は草ブロックを昔の名前で書いている
                if n == "minecraft:grass" {
                    *n = "minecraft:grass_block".into();
                }
            }
            l
        };
        let mut conds = vec![];
        for c in s.get("conditions").and_then(|x| x.as_array()).into_iter().flatten() {
            let b = c.get("minecraft:brightness_filter");
            let df = c.get("minecraft:difficulty_filter");
            let herd = match c.get("minecraft:herd") {
                Some(Value::Array(a)) => a.first().cloned(),
                x => x.cloned(),
            };
            let born_after = herd.as_ref().filter(|h| h.get("event").and_then(|e| e.as_str()).is_some_and(|e| e.ends_with("entity_born"))).map(|h| num(Some(h), "event_skip_count", 0.0) as i32);
            let permute = c
                .get("minecraft:permute_type")
                .and_then(|x| x.as_array())
                .into_iter()
                .flatten()
                .map(|p| (num(Some(p), "weight", 0.0) as u32, p.get("entity_type").and_then(|e| e.as_str()).map(String::from)))
                .collect();
            let dl = c.get("minecraft:density_limit");
            let hf = c.get("minecraft:height_filter");
            let ds = c.get("minecraft:distance_filter");
            let dname = |k: &str| df.and_then(|d| d.get(k)).and_then(|x| x.as_str()).map(String::from);
            conds.push(Cond {
                surface: c.get("minecraft:spawns_on_surface").is_some(),
                underground: c.get("minecraft:spawns_underground").is_some(),
                water: c.get("minecraft:spawns_underwater").is_some(),
                light: b.map(|_| (num(b, "min", 0.0) as i32, num(b, "max", 15.0) as i32)),
                difficulty: df.map(|_| (diff(&dname("min").unwrap_or_else(|| "peaceful".into())), diff(&dname("max").unwrap_or_else(|| "hard".into())))),
                weight: c.get("minecraft:weight").map(|w| num(Some(w), "default", 0.0) as u32).unwrap_or(100),
                herd: herd.as_ref().map(|h| (num(Some(h), "min_size", 1.0) as i32, num(Some(h), "max_size", 1.0) as i32)).unwrap_or((1, 1)),
                on: blocks(c.get("minecraft:spawns_on_block_filter")),
                not_on: blocks(c.get("minecraft:spawns_on_block_prevented_filter")),
                tags: vec![],
                biome: c.get("minecraft:biome_filter").map(BiomeFilter::parse),
                y: hf.map(|_| (num(hf, "min", -64.0) as i32, num(hf, "max", 320.0) as i32)),
                density: dl.map(|_| (num(dl, "surface", -1.0) as i32, num(dl, "underground", -1.0) as i32)).unwrap_or((-1, -1)),
                born_after,
                permute,
                distance: ds.map(|_| (num(ds, "min", 0.0) as f32, num(ds, "max", 1e9) as f32)),
            });
        }
        Some((id, Rules { population, conds }))
    }
}

/// バイオームの表（番号 → タグ）。data/vanilla/<版>/biomes.json（tools/biomes-from-bp.py）
fn biome_tags() -> &'static std::collections::HashMap<u32, Vec<String>> {
    static T: std::sync::OnceLock<std::collections::HashMap<u32, Vec<String>>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let raw: &[u8] = include_bytes!("../../../data/vanilla/1.26.66/biomes.json");
        let v: Value = serde_json::from_slice(raw).unwrap_or(Value::Null);
        let mut m = std::collections::HashMap::new();
        for (_, b) in v.as_object().into_iter().flatten() {
            let Some(id) = b.get(0).and_then(|x| x.as_u64()) else { continue };
            let tags = b.get(1).and_then(|x| x.as_array()).into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
            m.insert(id as u32, tags);
        }
        m
    })
}

/// その場所のバイオームのタグ（分からなければ None = ASSUMED_TAGS）
/// 雨も雪も降らない乾いたバイオームか（日光で燃えるモブが雨の間も燃える所）。
/// BDS 1.26.70.3 で撮った（12/17・雨・昼・空が見える所）: 砂漠・サバンナ・メサは燃えた。草原と雪原（ice_plains）は燃えず、雪原は晴れにすると燃えた
/// （雪も雨と同じく燃えるのを止める。ticking/nature.rs の rained_on は雪の所も「雨に当たらない」に入れるが、燃えるのには使えない）
pub fn no_rain_at(sh: &Shared, p: [i32; 3]) -> bool {
    biome_tags_at(sh, p).is_some_and(|t| t.iter().any(|x| matches!(x.as_str(), "desert" | "mesa" | "savanna")))
}

pub fn biome_tags_at(sh: &Shared, p: [i32; 3]) -> Option<&'static [String]> {
    let id = biome_at(sh, p)?;
    tags_of(id)
}

/// バイオームの番号 → タグ（BDS の biomes/*.json）
pub fn tags_of(id: u32) -> Option<&'static [String]> {
    biome_tags().get(&id).map(|v| v.as_slice()).or_else(|| crate::game::bp::biome::by_id(id).map(|d| d.tags.as_slice()))
}

/// バイオームの名前（mc:salt_flats・minecraft:desert・desert）→ (表示の名前, 番号)
pub fn biome_id_of(name: &str) -> Option<(String, u32)> {
    if let Some(d) = crate::game::bp::biome::by_name(name) {
        return Some((d.name.clone(), d.id as u32));
    }
    static NAMES: std::sync::OnceLock<std::collections::HashMap<String, u32>> = std::sync::OnceLock::new();
    let m = NAMES.get_or_init(|| {
        let raw: &[u8] = include_bytes!("../../../data/vanilla/1.26.66/biomes.json");
        let v: Value = serde_json::from_slice(raw).unwrap_or(Value::Null);
        v.as_object().into_iter().flatten().filter_map(|(n, b)| Some((n.clone(), b.get(0)?.as_u64()? as u32))).collect()
    });
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    m.get(short).map(|i| (format!("minecraft:{short}"), *i))
}

/// /locate biome: 保存してあるチャンクの中で、from から四角の輪で外へ 64 ブロックおきに探す（半径 3200 まで）。
/// そこに無ければ、BDS と同じく生成の仕組みから探す（まだ無い所・洞窟のバイオームも。半径 6400）。y は地表（Data3D の高さ）
pub fn locate_biome(sh: &Shared, name: &str, from: [i32; 2]) -> Option<(String, [i32; 3])> {
    let (full, want) = biome_id_of(name)?;
    let w = sh.world()?;
    const STEP: i32 = 64;
    for r in 0..=(3200 / STEP) {
        for i in -r..=r {
            let ring: [(i32, i32); 4] = [(i, -r), (i, r), (-r, i), (r, i)];
            for (k, (dx, dz)) in ring.into_iter().enumerate() {
                if r == 0 && k > 0 || (k >= 2 && (i == -r || i == r)) {
                    continue;
                }
                let (x, z) = (from[0] + dx * STEP, from[1] + dz * STEP);
                let Some(raw) = w.raw_record(x >> 4, z >> 4, crate::world::bedrock::TAG_DATA3D, &sh.blocks, sh.fallback_block) else { continue };
                let hi = (((z & 15) << 4) | (x & 15)) as usize * 2;
                let top = raw.get(hi..hi + 2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32 - 64).unwrap_or(64);
                if biome_in_data3d(&raw, [x, top.max(crate::world::terrain_gen::y_cur().0), z]) == Some(want) {
                    return Some((full, [x, top, z]));
                }
                // 洞窟のバイオーム（氷の洞窟・鍾乳洞など）は地表より下にある
                if let Some(y) = (crate::world::terrain_gen::y_cur().0..top).step_by(16).find(|y| biome_in_data3d(&raw, [x, *y, z]) == Some(want)) {
                    return Some((full, [x, y + 8, z]));
                }
            }
        }
    }
    // まだ作っていない所は、生成の仕組みから探す（バニラの地形のワールドだけ）
    crate::worldgen::server::locate_biome(0, want, from[0], from[1], 6400, 64).map(|p| (full, p))
}

/// チャンクの Data3D からバイオームの番号（地上のみ。y は -64 から 16 ずつの区切り）
pub fn biome_at(sh: &Shared, p: [i32; 3]) -> Option<u32> {
    let w = sh.world()?;
    let raw = w.raw_record(p[0] >> 4, p[2] >> 4, crate::world::bedrock::TAG_DATA3D, &sh.blocks, sh.fallback_block)?;
    biome_in_data3d(&raw, p)
}

/// Data3D（高さ 512 バイト + サブチャンクごとのバイオームの並び。-64 から）から 1 か所を読む。
pub fn biome_in_data3d(d: &[u8], p: [i32; 3]) -> Option<u32> {
    let want = ((p[1] + 64) >> 4).max(0) as usize;
    let idx = (((p[0] & 15) << 8) | ((p[2] & 15) << 4) | (p[1] & 15)) as usize;
    let mut i = 512usize;
    let rd = |i: usize| -> Option<u32> { Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?)) };
    let mut last: Option<u32> = None;
    for sub in 0..=want {
        let h = *d.get(i)?;
        i += 1;
        let bits = h >> 1;
        if bits == 0x7f {
            // 前と同じ
            if sub == want {
                return last;
            }
            continue;
        }
        let words = crate::world::bedrock::word_count(bits);
        let wstart = i;
        i += words * 4;
        let n = if bits == 0 {
            1
        } else {
            let n = rd(i)? as usize;
            i += 4;
            n
        };
        let pal = i;
        i += n * 4;
        let v = if bits == 0 {
            rd(pal)?
        } else {
            let per = 32 / bits as usize;
            let word = rd(wstart + (idx / per) * 4)?;
            let k = (word >> ((idx % per) * bits as usize)) & ((1u32 << bits) - 1);
            rd(pal + k as usize * 4)?
        };
        if sub == want {
            return Some(v);
        }
        last = Some(v);
    }
    last
}


/// バイオームを見ないあいだ、どこにでもあるとみなすタグ。
const ASSUMED_TAGS: &[&str] = &["monster", "animal", "overworld", "overworld_generation"];

/// バイオームのタグを持つか（biome が None なら ASSUMED_TAGS）
fn has_tag(biome: Option<&[String]>, t: &str) -> bool {
    match biome {
        Some(b) => b.iter().any(|x| x == t),
        None => ASSUMED_TAGS.contains(&t),
    }
}

fn tags_ok(tags: &[(String, bool)], biome: Option<&[String]>) -> bool {
    tags.iter().all(|(t, req)| {
        let has = if let Some(any) = t.strip_prefix("any:") { any.split(',').any(|x| has_tag(biome, x)) } else { has_tag(biome, t) };
        has == *req
    })
}

/// 自然に湧かせるモブ（表の作りが同じなので、ここへ足せば湧く）。
pub const NATURAL: &[&str] = &[
    "minecraft:zombie",
    "minecraft:skeleton",
    "minecraft:creeper",
    "minecraft:spider",
    "minecraft:enderman",
    "minecraft:cow",
    "minecraft:pig",
    "minecraft:sheep",
    "minecraft:chicken",
    // バイオームで決まる敵（砂漠のハスク・凍ったバイオームのストレイ）とウィッチ
    "minecraft:husk",
    "minecraft:stray",
    "minecraft:witch",
    // 海・川の水の中（spawn_rules の spawns_underwater。12/14 まで NATURAL に無く、ドラウンドは自然に 1 体も湧かなかった）
    "minecraft:drowned",
    // 水の動物（spawn_rules の water_animal / 海のイカ・イルカ・オウムガイ。12/14 まで NATURAL に無く自然には湧かなかった。
    // BDS 1.26.70.3 の海ではタラ・サケ・熱帯魚・イルカ・オウムガイが湧いた）
    "minecraft:cod",
    "minecraft:salmon",
    "minecraft:tropicalfish",
    "minecraft:pufferfish",
    "minecraft:squid",
    "minecraft:dolphin",
    "minecraft:nautilus",
    // 繁茂した洞窟の池（粘土の上の水）。12/21 まで NATURAL に無く、自然には 1 体も湧かなかった（運営「繁茂の洞窟にウーパールーパーがスポーンしない」）
    "minecraft:axolotl",
    // 1.26.70: 氷の洞窟・凍った山のフロストバイト
    "minecraft:frostbite",
    // spawn_rules があるのに 12/22 まで入っておらず、自然には 1 体も湧かなかったもの（BDS 1.26.70 の spawn_rules。
    // 騎手つきで湧く camel_husk・zombie_horse は、騎手の処理が無いのでまだ入れていない）
    "minecraft:armadillo",
    "minecraft:bat",
    "minecraft:bee",
    "minecraft:bogged",
    "minecraft:camel",
    "minecraft:cave_spider",
    "minecraft:donkey",
    "minecraft:fox",
    "minecraft:frog",
    "minecraft:glow_squid",
    "minecraft:goat",
    "minecraft:horse",
    "minecraft:llama",
    "minecraft:mooshroom",
    "minecraft:ocelot",
    "minecraft:panda",
    "minecraft:parched",
    "minecraft:parrot",
    "minecraft:polar_bear",
    "minecraft:rabbit",
    "minecraft:sulfur_cube",
    "minecraft:turtle",
    "minecraft:wolf",
];

/// 空の明るさ（時刻から。0〜15）。
pub fn sky_level(time: i64, raining: bool) -> i32 {
    let t = time.rem_euclid(24000);
    let l = match t {
        0..=12000 => 15,
        12001..=13800 => 15 - ((t - 12000) * 11 / 1800) as i32,
        13801..=22200 => 4,
        22201..=23999 => 4 + ((t - 22200) * 11 / 1800) as i32,
        _ => 15,
    };
    if raining { (l - 3).max(4) } else { l }
}

/// 空の光（light.rs の時刻を引く前の値）から、時刻と雨の分を引いた値。sky は sky_level の値。
pub fn sky_now(raw: i32, sky: i32) -> i32 {
    (raw - (15 - sky)).max(0)
}

/// 湧く場所の様子（natural_spawn が作る）
pub struct Spot<'a> {
    pub p: [i32; 3],
    pub surface: bool,
    /// 水の中（spawns_underwater の条件だけ通る）
    pub water: bool,
    pub light: i32,
    pub difficulty: i32,
    /// バイオームのタグ（None = 分からない）
    pub biome: Option<&'a [String]>,
    /// いちばん近いプレイヤーまでの距離
    pub player_dist: f32,
}

/// 条件 c がその場所の種類に合うか。
/// - spawns_underwater の付いた条件は水のマスだけ。spawns_on_surface と一緒に書かれた物（イルカ・イカ・オウムガイ・ドラウンド）は
///   「水面の水の中」の意味で、陸の地表には湧かない（BDS と同じ。前は浜・島にイルカやイカが湧いた）
/// - 水のマスは、地上の水（海・川）なら spawns_on_surface の条件、洞窟の水なら spawns_underground の条件（どちらも無いガーディアンはどこでも）
pub fn place_ok(c: &Cond, water: bool, surface: bool) -> bool {
    if water {
        c.water && ((surface && c.surface) || (!surface && c.underground) || (!c.surface && !c.underground))
    } else {
        !c.water && ((surface && c.surface) || (!surface && c.underground))
    }
}

/// 選んだモブ（表の番号・群れの数・何体めから子供か・替わる種類）
pub struct Pick {
    pub def: usize,
    pub n: i32,
    pub born_after: Option<i32>,
    pub permute: Vec<(u32, Option<String>)>,
}

impl Pick {
    /// i 体めに湧かせる種類（permute_type）
    pub fn def_at(&self, tables: &super::defs::MobTables, rng: &mut crate::game::items::Rng) -> usize {
        let total: u32 = self.permute.iter().map(|x| x.0).sum();
        if total == 0 {
            return self.def;
        }
        let mut r = (rng.next() % total as u64) as u32;
        for (w, id) in &self.permute {
            if r < *w {
                return id.as_deref().and_then(|n| tables.find(n)).unwrap_or(self.def);
            }
            r -= w;
        }
        self.def
    }
}

/// 湧く場所でのモブ選び（重みで）。返すのは (表の番号, 群れの数)。
/// caps_ok は population の上限、density は表の番号 → まわりの同じ種類の数（地上・洞窟は Spot に合わせて呼ぶ側が分ける）。
pub fn choose(
    tables: &super::defs::MobTables,
    t: &mut Terrain,
    sh: &Shared,
    spot: &Spot,
    caps_ok: &dyn Fn(&str) -> bool,
    density: &dyn Fn(usize) -> i32,
    rng: &mut crate::game::items::Rng,
) -> Option<Pick> {
    let p = spot.p;
    let below = t.block(sh, [p[0], p[1] - 1, p[2]]);
    let below_name = sh.blocks.by_hash(below).map(|b| b.name.as_str()).unwrap_or("");
    let mut cands: Vec<(usize, &Cond)> = vec![];
    for &idx in &tables.natural {
        let name = tables.defs[idx].id.as_str();
        // ファントムは眠らない日数で湧く（phantom.rs）。spawn_rules にはあるが自然には湧かせない
        if name == "minecraft:phantom" {
            continue;
        }
        let Some(r) = tables.spawn.get(name) else { continue };
        if !caps_ok(&r.population) {
            continue;
        }
        // 水の動物（魚・イカ・イルカ）は水のマスでしか湧かせない。熱帯魚などの「地下」の条件（ラッシュ洞窟）が水のない地下のマスに当たって、
        // 陸に魚が湧いていた（12/16 運営「熱帯魚が水じゃない場所にスポーンする」）
        if !spot.water && r.population == "water_animal" {
            continue;
        }
        for c in &r.conds {
            if !place_ok(c, spot.water, spot.surface) || c.weight == 0 {
                continue;
            }
            if c.light.is_some_and(|(lo, hi)| spot.light < lo || spot.light > hi) || c.difficulty.is_some_and(|(lo, hi)| spot.difficulty < lo || spot.difficulty > hi) {
                continue;
            }
            // 下のブロック（spawns_on_block_filter）。水のマスでも見る: ウーパールーパーは水の底の粘土の上だけ
            if !c.on.is_empty() && !c.on.iter().any(|b| b == below_name) {
                continue;
            }
            if c.not_on.iter().any(|b| b == below_name) {
                continue;
            }
            if c.y.is_some_and(|(lo, hi)| p[1] < lo || p[1] > hi) || !tags_ok(&c.tags, spot.biome) {
                continue;
            }
            if c.biome.as_ref().is_some_and(|f| !f.eval(&|tag| has_tag(spot.biome, tag))) {
                continue;
            }
            if c.distance.is_some_and(|(lo, hi)| spot.player_dist < lo || spot.player_dist > hi) {
                continue;
            }
            let lim = if spot.surface { c.density.0 } else { c.density.1 };
            if lim >= 0 && density(idx) >= lim {
                continue;
            }
            cands.push((idx, c));
        }
    }
    let total: u32 = cands.iter().map(|c| c.1.weight).sum();
    if total == 0 {
        return None;
    }
    let mut x = (rng.next() % total as u64) as u32;
    for (idx, c) in cands {
        if x < c.weight {
            return Some(Pick { def: idx, n: rng.range(c.herd.0, c.herd.1.max(c.herd.0)), born_after: c.born_after, permute: c.permute.clone() });
        }
        x -= c.weight;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biome_filter_tree() {
        let f = BiomeFilter::parse(&serde_json::json!({"all_of": [
            {"test": "has_biome_tag", "value": "overworld"},
            {"any_of": [{"test": "has_biome_tag", "value": "forest"}, {"test": "has_biome_tag", "value": "plains"}]},
            {"test": "has_biome_tag", "operator": "!=", "value": "frozen"}
        ]}));
        let tags = |l: &'static [&'static str]| move |t: &str| l.contains(&t);
        assert!(f.eval(&tags(&["overworld", "plains"])));
        assert!(!f.eval(&tags(&["overworld", "desert"])));
        assert!(!f.eval(&tags(&["overworld", "forest", "frozen"])));
        let n = BiomeFilter::parse(&serde_json::json!({"none_of": [{"test": "has_biome_tag", "value": "ocean"}]}));
        assert!(n.eval(&tags(&["plains"])));
        assert!(!n.eval(&tags(&["ocean"])));
    }

    #[test]
    fn axolotl_cave_water() {
        let j: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/vanilla/1.26.66/bp/spawn_rules/axolotl.json")).unwrap()).unwrap();
        let (id, r) = Rules::from_bp(&j).unwrap();
        assert_eq!(id, "minecraft:axolotl");
        assert!(NATURAL.contains(&"minecraft:axolotl"));
        let c = &r.conds[0];
        assert_eq!(c.on, vec!["minecraft:clay".to_string()]);
        // 洞窟の水だけ（地上の水・洞窟の陸・地上の陸では湧かない）
        assert!(place_ok(c, true, false));
        assert!(!place_ok(c, true, true));
        assert!(!place_ok(c, false, false));
        assert!(!place_ok(c, false, true));
        // タラ（地上の水）は洞窟の水には湧かない・ガーディアン（どちらも無い）は両方
        let j: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/vanilla/1.26.66/bp/spawn_rules/cod.json")).unwrap()).unwrap();
        let c = &Rules::from_bp(&j).unwrap().1.conds[0];
        assert!(place_ok(c, true, true) && !place_ok(c, true, false));
        let j: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/data/vanilla/1.26.66/bp/spawn_rules/guardian.json")).unwrap()).unwrap();
        let c = &Rules::from_bp(&j).unwrap().1.conds[0];
        assert!(place_ok(c, true, true) && place_ok(c, true, false));
    }

    #[test]
    fn bp_rules() {
        let j = serde_json::json!({"format_version": "1.8.0", "minecraft:spawn_rules": {
            "description": {"identifier": "mc:goblin", "population_control": "monster"},
            "conditions": [{
                "minecraft:spawns_on_surface": {}, "minecraft:spawns_underground": {},
                "minecraft:brightness_filter": {"min": 0, "max": 7, "adjust_for_weather": true},
                "minecraft:difficulty_filter": {"min": "easy", "max": "hard"},
                "minecraft:weight": {"default": 30},
                "minecraft:herd": {"min_size": 1, "max_size": 3},
                "minecraft:density_limit": {"surface": 4, "underground": 6},
                "minecraft:spawns_on_block_filter": ["grass_block", {"name": "minecraft:stone"}],
                "minecraft:biome_filter": {"test": "has_biome_tag", "value": "forest"}
            }]
        }});
        let (id, r) = Rules::from_bp(&j).unwrap();
        assert_eq!(id, "mc:goblin");
        assert_eq!(r.population, "monster");
        let c = &r.conds[0];
        assert!(c.surface && c.underground && !c.water);
        assert_eq!(c.light, Some((0, 7)));
        assert_eq!(c.difficulty, Some((1, 3)));
        assert_eq!((c.weight, c.herd, c.density), (30, (1, 3), (4, 6)));
        assert_eq!(c.on, vec!["minecraft:grass_block".to_string(), "minecraft:stone".to_string()]);
        assert!(c.biome.as_ref().unwrap().eval(&|t| t == "forest"));
    }

    /// フロストバイト（26.70）: 氷の洞窟では地上でも地下でも湧き、凍った海・川・凍った山頂・氷樹では地上だけ。平原では湧かない
    #[test]
    fn frostbite_rules() {
        let raw = include_str!("../../../data/vanilla/1.26.66/bp/spawn_rules/frostbite.json");
        let j: Value = serde_json::from_str(raw).expect("frostbite.json");
        let (id, r) = Rules::from_bp(&j).unwrap();
        assert_eq!(id, "minecraft:frostbite");
        // (地上で湧く, 地下で湧く)
        let at = |biome: u32| {
            let tags = tags_of(biome).expect("タグ");
            let has = |t: &str| tags.iter().any(|x| x == t);
            let ok: Vec<&Cond> = r.conds.iter().filter(|c| c.biome.as_ref().is_none_or(|f| f.eval(&has))).collect();
            (ok.iter().any(|c| c.surface), ok.iter().any(|c| c.underground))
        };
        assert_eq!(at(196), (true, true), "氷の洞窟");
        assert_eq!(at(46), (true, false), "凍った海");
        assert_eq!(at(11), (true, false), "凍った川");
        assert_eq!(at(183), (true, false), "凍った山頂");
        assert_eq!(at(140), (true, false), "氷樹");
        assert_eq!(at(1), (false, false), "平原");
        assert!(NATURAL.contains(&"minecraft:frostbite"));
    }

    #[test]
    fn data3d_biome() {
        // 高さ 512 バイト、1 つ目のサブチャンクは 1 色（平原 1）、2 つ目は 1 bit（0 → 4 森, 1 → 21 ジャングル）、3 つ目は前と同じ
        let mut d = vec![0u8; 512];
        d.push(1);
        d.extend(1u32.to_le_bytes());
        d.push((1 << 1) | 1);
        let mut words = vec![0u32; 128];
        // idx = (x<<8)|(z<<4)|y の x=0,z=0,y=1 → bit 1 を 1 に
        words[0] = 1 << 1;
        for w in &words {
            d.extend(w.to_le_bytes());
        }
        d.extend(2u32.to_le_bytes());
        d.extend(4u32.to_le_bytes());
        d.extend(21u32.to_le_bytes());
        d.push((0x7f << 1) | 1);
        assert_eq!(biome_in_data3d(&d, [5, -60, 7]), Some(1));
        assert_eq!(biome_in_data3d(&d, [0, -48, 0]), Some(4));
        assert_eq!(biome_in_data3d(&d, [0, -47, 0]), Some(21));
        assert_eq!(biome_in_data3d(&d, [0, -31, 0]), Some(21));
    }
}

/// 雪の積もった地面（12/24）: 歩ける・湧ける・雪の上面へ出る。本物の Shared（バニラの表）の上で、Terrain の覚えにブロックを並べて試す
#[cfg(test)]
mod snow_tests {
    use super::*;
    use crate::game::blocks::state;
    use crate::game::mobs::path;

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap())
    }
    /// y=199 に石の床、y=200 に f の物、その上は空気
    fn field(sh: &Shared, f: impl Fn(i32, i32) -> u32) -> Terrain {
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let mut t = Terrain::default();
        for x in -4..=8 {
            for z in -4..=4 {
                t.memo.insert([x, 199, z], stone);
                t.memo.insert([x, 200, z], f(x, z));
                for y in 201..=206 {
                    t.memo.insert([x, y, z], sh.air);
                }
            }
        }
        t
    }
    fn snow(sh: &Shared, height: i32) -> u32 {
        state::of(&sh.blocks, "minecraft:snow_layer", &[("height", state::V::I(height))]).unwrap()
    }

    #[test]
    fn mobs_walk_over_snow() {
        let sh = shared();
        for height in 0..8 {
            let s = snow(&sh, height);
            let mut t = field(&sh, |_, _| s);
            // 0.6 より高い雪（6 枚から）は、道の上では 1 つ上のマスに立つ
            let y = if height < 5 { 200 } else { 201 };
            let route = path::find(&mut t, &sh, [0, y, 0], [4, y, 0], 2, true, 2000);
            assert_eq!(route.last().map(|p| (p[0], p[2])), Some((4, 0)), "雪 {} 枚の床で道が無い: {route:?}", height + 1);
        }
        // 1 枚の雪は体に当たらない・2 枚から当たる
        let (one, two) = (snow(&sh, 0), snow(&sh, 1));
        let mut t = field(&sh, |x, _| if x < 2 { one } else { two });
        assert!(t.passable(&sh, [0, 200, 0]) && !t.passable(&sh, [2, 200, 0]));
    }

    /// 天井の高さごとに入る種類（BDS 1.26.70.3 12/25・KaroCeil）
    #[test]
    fn low_ceilings_like_bds() {
        let sh = shared();
        let b = |n: &str, st: &[(&str, state::V)]| state::of(&sh.blocks, n, st).unwrap();
        let stone = b("minecraft:stone", &[]);
        let door = b("minecraft:trapdoor", &[("upside_down_bit", state::V::B(true)), ("open_bit", state::V::B(false))]);
        let slab = b("minecraft:smooth_stone_slab", &[("minecraft:vertical_half", state::V::S("top".into()))]);
        let button = b("minecraft:wooden_button", &[("facing_direction", state::V::I(0)), ("button_pressed_bit", state::V::B(false))]);
        let pressed = b("minecraft:stone_button", &[("facing_direction", state::V::I(0)), ("button_pressed_bit", state::V::B(true))]);
        let ids = ["minecraft:enderman", "minecraft:zombie", "minecraft:skeleton", "minecraft:creeper", "minecraft:spider"];
        // (足のマス, 頭のマス, その上, 入る種類の数 = ids の後ろから)
        for (name, feet, head, over, n) in [
            ("開けた所", sh.air, sh.air, sh.air, 5),
            ("石 2.0", sh.air, sh.air, stone, 4),
            ("雪 2 枚・石 2.0", snow(&sh, 1), sh.air, stone, 4),
            ("上付きトラップドア", sh.air, door, stone, 2),
            ("上付きハーフ", sh.air, slab, stone, 1),
            ("石 1.0", sh.air, stone, stone, 0),
            ("天井のボタン", sh.air, button, stone, 2),
            ("天井の押したボタン", sh.air, pressed, stone, 4),
        ] {
            let mut t = field(&sh, |_, _| feet);
            for x in -4..=8 {
                for z in -4..=4 {
                    t.memo.insert([x, 201, z], head);
                    t.memo.insert([x, 202, z], over);
                }
            }
            let up = floor_at(&mut t, &sh, [0, 200, 0]);
            for (i, id) in ids.iter().enumerate() {
                let d = &crate::game::mobs::tables().defs[crate::game::mobs::tables().find(id).unwrap()];
                assert_eq!(up.is_some_and(|u| roomy(&mut t, &sh, d, [0, 200, 0], u)), i >= 5 - n, "{name} {id}");
            }
        }
    }

    /// 足のマスの物（BDS 1.26.70.3・KaroHead16 / KaroHead16c）
    #[test]
    fn feet_blocks_like_bds() {
        let sh = shared();
        for (n, ok) in [("stone_pressure_plate", false), ("wooden_button", false), ("redstone_wire", false), ("rail", false), ("golden_rail", false), ("lever", false), ("standing_sign", false), ("unpowered_repeater", false), ("trip_wire", true), ("short_grass", true), ("poppy", true), ("web", true)] {
            let h = sh.blocks.default_of(&format!("minecraft:{n}")).unwrap().network_hash;
            let mut t = field(&sh, |_, _| h);
            assert_eq!(floor_ok(&mut t, &sh, [0, 199, 0]), ok, "{n}");
        }
    }

    #[test]
    fn mobs_spawn_on_snow() {
        let sh = shared();
        for height in 0..8 {
            let s = snow(&sh, height);
            let mut t = field(&sh, |_, _| s);
            assert_eq!(stand(&mut t, &sh, [0, 200, 0], 2), Some(height as f32 * 0.125), "雪 {} 枚", height + 1);
            // 幅の広いモブ（クモ 1.4）も、同じ高さの雪の上なら入る
            let spider = &crate::game::mobs::tables().defs[crate::game::mobs::tables().find("minecraft:spider").unwrap()];
            assert!(roomy(&mut t, &sh, spider, [0, 200, 0], height as f32 * 0.125), "クモ・雪 {} 枚", height + 1);
        }
        let s = snow(&sh, 1);
        // 低い天井: 雪に持ち上がって頭がつかえる所には出さない（1 枚なら出る）
        let stone = state::of(&sh.blocks, "minecraft:stone", &[]).unwrap();
        let mut t = field(&sh, |_, _| s);
        t.memo.insert([0, 202, 0], stone);
        assert_eq!(stand(&mut t, &sh, [0, 200, 0], 2), None);
        t.memo.insert([0, 200, 0], snow(&sh, 0));
        assert_eq!(stand(&mut t, &sh, [0, 200, 0], 2), Some(0.0));
        // じゅうたんの床には湧かない（BDS と同じ）
        let carpet = state::of(&sh.blocks, "minecraft:white_carpet", &[]).unwrap();
        let mut t = field(&sh, |_, _| carpet);
        assert_eq!(stand(&mut t, &sh, [0, 200, 0], 2), None);
        // 隣の雪のほうが高い・隣が石: クモは入らない
        let hi = snow(&sh, 4);
        for side in [hi, stone] {
            let mut t = field(&sh, |x, _| if x == 1 { side } else { s });
            let spider = &crate::game::mobs::tables().defs[crate::game::mobs::tables().find("minecraft:spider").unwrap()];
            assert!(!roomy(&mut t, &sh, spider, [0, 200, 0], 0.125));
        }
    }
}

#[cfg(test)]
mod floor_tests {
    /// 湧く床・湧かない床（BDS 1.26.70.3 で 12/14 に数えた結果）
    #[test]
    fn spawn_floors_like_bds() {
        let blocks = crate::data::Blocks::load();
        let tables = crate::game::items::Tables::load(&crate::data::vanilla_items());
        let set = super::no_floor_set(&blocks, &tables);
        // その名前の状態のうち、湧かない床になっている数と全部の数
        let count = |n: &str| {
            let all: Vec<u32> = blocks.states.iter().filter(|s| s.name == format!("minecraft:{n}")).map(|s| s.network_hash).collect();
            assert!(!all.is_empty(), "{n} が無い");
            (all.iter().filter(|h| set.contains(h)).count(), all.len())
        };
        for n in [
            "stone", "ice", "packed_ice", "blue_ice", "snow", "soul_sand", "soul_soil", "farmland", "mud", "slime", "honey_block", "observer", "redstone_block", "crafting_table", "obsidian",
            "grass_block", "dirt", "deepslate", "netherrack",
        ] {
            assert_eq!(count(n).0, 0, "{n} は湧く床");
        }
        for n in [
            "white_carpet", "moss_carpet", "glass", "white_stained_glass", "tinted_glass", "glass_pane", "red_stained_glass_pane", "oak_leaves", "birch_leaves", "azalea_leaves",
            "cherry_leaves", "mangrove_leaves", "oak_stairs", "stone_stairs", "barrier", "bedrock", "grass_path", "hopper", "chest", "scaffolding", "oak_fence",
            "cobblestone_wall", "mangrove_roots", "copper_grate", "enchanting_table",
        ] {
            let (no, all) = count(n);
            assert_eq!(no, all, "{n} は湧かない床（{no}/{all}）");
        }
        // ハーフは上付きだけ湧く
        let (no, all) = count("smooth_stone_slab");
        assert!(no > 0 && no < all, "ハーフ {no}/{all}");
    }
}

