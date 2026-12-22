//! クライアントへ送るコマンドの形（AvailableCommands）。BDS 1.26.66 が送る生のパケットを起動時に 1 回だけ読み、
//! 実装したコマンドだけを残して組み直す（列挙・補完・チェーンの形は BDS のまま）。
//! 権限（any/gamedirectors/admin/host/owner）とチート（flags の 0x80 = チートでなくても使える）で絞る。

use crate::proto::io::{Reader, Writer};
use super::cmd_syntax::{Kind, Param};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// BDS の 1 コマンド。
pub struct BdsCommand {
    pub name: String,
    /// 0 any・1 gamedirectors・2 admin・3 host・4 owner・5 internal
    pub level: u8,
    pub flags: u16,
    pub aliases: Vec<String>,
    /// 並び（オーバーロード）ごとの欄（型の番号・省けるか）
    pub overloads: Vec<Vec<(u32, bool)>>,
    /// パケットの中のこのコマンドの部分（そのまま写す）
    raw: std::ops::Range<usize>,
}

impl BdsCommand {
    /// allow-cheats=false でも使えるか（BDS の flags 0x80）。
    pub fn not_cheat(&self) -> bool {
        self.flags & 0x80 != 0
    }
}

pub struct BdsTree {
    body: Vec<u8>,
    /// 列挙の値（独自コマンドの別名を足すとき、この後ろへ足す）
    values: Vec<String>,
    /// 値の一覧の後ろ〜列挙の前（チェーンの値・suffix。数も含む）
    mid: std::ops::Range<usize>,
    /// 列挙の名前（並びが番号）と、列挙の中身（数を除く）
    enum_names: Vec<String>,
    /// 列挙の中身（values の番号）
    enums: Vec<Vec<u32>>,
    enums_raw: std::ops::Range<usize>,
    /// チェーンの列挙（数も含む）
    chained_enums: std::ops::Range<usize>,
    /// 動的な列挙（soft enum）の数と中身（数を除く）、そのあとの制約（数も含む）
    soft_count: u32,
    soft_raw: std::ops::Range<usize>,
    constraints: std::ops::Range<usize>,
    /// コマンドの一覧より前（列挙の値・チェーンの値・suffix・列挙・チェーン）
    head: std::ops::Range<usize>,
    /// コマンドの一覧より後（動的な列挙・制約）
    tail: std::ops::Range<usize>,
    pub commands: Vec<BdsCommand>,
    /// 名前・別名 → commands の番号
    by_name: HashMap<String, usize>,
    /// 数の単位（xp 5L の l、schedule の t・s・d）
    suffixes: Vec<String>,
    /// コマンドごとの並び（cmd_syntax.rs で確かめる形。初めて使うときに作る）
    shapes: OnceLock<Vec<Vec<Vec<Param>>>>,
}

fn level_of(s: &str) -> u8 {
    match s {
        "any" => 0,
        "gamedirectors" => 1,
        "admin" => 2,
        "host" => 3,
        "owner" => 4,
        _ => 5,
    }
}

fn parse(body: Vec<u8>) -> crate::proto::io::Result<BdsTree> {
    let mut r = Reader::new(&body);
    let mut values = vec![];
    for _ in 0..r.varu32()? {
        values.push(r.string()?);
    }
    let mid_start = r.off;
    for _ in 0..r.varu32()? {
        r.string()?; // チェーンの値
    }
    let mut suffixes = vec![];
    for _ in 0..r.varu32()? {
        suffixes.push(r.string()?);
    }
    let mid = mid_start..r.off;
    let mut enums: Vec<Vec<u32>> = vec![];
    let mut enum_names = vec![];
    let n_enums = r.varu32()?;
    let enums_start = r.off;
    for _ in 0..n_enums {
        enum_names.push(r.string()?);
        let n = r.varu32()?;
        let mut idx = vec![];
        for _ in 0..n {
            idx.push(r.u32()?);
        }
        enums.push(idx);
    }
    let enums_raw = enums_start..r.off;
    let ce_start = r.off;
    for _ in 0..r.varu32()? {
        r.string()?;
        for _ in 0..r.varu32()? {
            r.varu32()?;
            r.varu32()?;
        }
    }
    let chained_enums = ce_start..r.off;
    let head = 0..r.off;
    let n = r.varu32()?;
    let mut commands = vec![];
    let mut by_name = HashMap::new();
    for _ in 0..n {
        let start = r.off;
        let name = r.string()?;
        r.string()?; // 説明
        let flags = r.u16()?;
        let level = level_of(&r.string()?);
        let alias = r.u32()?;
        for _ in 0..r.varu32()? {
            r.u32()?;
        }
        let mut overloads = vec![];
        for _ in 0..r.varu32()? {
            r.bool()?;
            let mut ps = vec![];
            for _ in 0..r.varu32()? {
                r.string()?;
                let t = r.u32()?;
                ps.push((t, r.bool()?));
                r.u8()?;
            }
            overloads.push(ps);
        }
        let aliases: Vec<String> = enums.get(alias as usize).map(|e| e.iter().filter_map(|&i| values.get(i as usize).cloned()).collect()).unwrap_or_default();
        by_name.insert(name.clone(), commands.len());
        for a in &aliases {
            by_name.entry(a.clone()).or_insert(commands.len());
        }
        commands.push(BdsCommand { name, level, flags, aliases, overloads, raw: start..r.off });
    }
    let tail = r.off..body.len();
    let soft_count = r.varu32()?;
    let soft_start = r.off;
    for _ in 0..soft_count {
        r.string()?;
        for _ in 0..r.varu32()? {
            r.string()?;
        }
    }
    let soft_raw = soft_start..r.off;
    let constraints = r.off..body.len();
    Ok(BdsTree { body, values, mid, enum_names, enums, enums_raw, chained_enums, soft_count, soft_raw, constraints, head, tail, commands, by_name, suffixes, shapes: OnceLock::new() })
}

/// KDS だけのゲームルール（survival.rs の KDS_ONLY_RULES）の名前を、/gamerule の真偽値の枠の列挙「BoolGameRule」へ足す。
/// 足さないと、クライアントが列挙に無い名前を構文エラーにして送らず、ゲーム内から操作できない（12/15）。
/// 値の一覧の後ろへ名前を足し、列挙の末尾へ番号を足して、列挙より前を組み直す（コマンド以降はそのまま）。
fn with_kds_rules(body: Vec<u8>) -> Vec<u8> {
    let Ok(t) = parse(body.clone()) else { return body };
    let Some(ei) = t.enum_names.iter().position(|n| n == "BoolGameRule") else { return body };
    let mut values = t.values.clone();
    let mut enums = t.enums.clone();
    let mut changed = false;
    for name in crate::game::survival::KDS_ONLY_RULES {
        let vi = match values.iter().position(|v| v == name) {
            Some(i) => i as u32,
            None => {
                values.push(name.to_string());
                values.len() as u32 - 1
            }
        };
        if !enums[ei].contains(&vi) {
            enums[ei].push(vi);
            changed = true;
        }
    }
    if !changed {
        return body;
    }
    let mut w = Writer::new();
    w.varu32(values.len() as u32);
    for v in &values {
        w.string(v);
    }
    w.bytes(&body[t.mid.clone()]);
    w.varu32(t.enum_names.len() as u32);
    for (n, idx) in t.enum_names.iter().zip(&enums) {
        w.string(n).varu32(idx.len() as u32);
        for &i in idx {
            w.u32(i);
        }
    }
    w.bytes(&body[t.chained_enums.start..]);
    w.into_inner()
}

static TREE: OnceLock<BdsTree> = OnceLock::new();
static BUILT: OnceLock<Mutex<HashMap<(u8, bool, u64), Vec<u8>>>> = OnceLock::new();

/// 1 コマンドを書く。運営の設定（cmd_perms）で段を変えていれば、段の文字だけ書き換える
fn write_cmd(w: &mut Writer, t: &BdsTree, c: &BdsCommand) {
    let raw = &t.body[c.raw.clone()];
    let Some(l) = super::cmd_perms::level_override(&c.name) else {
        w.bytes(raw);
        return;
    };
    let mut r = Reader::new(raw);
    let (Ok(name), Ok(desc), Ok(flags), Ok(_)) = (r.string(), r.string(), r.u16(), r.string()) else {
        w.bytes(raw);
        return;
    };
    w.string(&name).string(&desc).u16(flags).string(level_name(l));
    w.bytes(&raw[r.off..]);
}

/// 送る段（運営の設定で変えていればそれ）
pub fn level_of_cmd(c: &BdsCommand) -> u8 {
    super::cmd_perms::level_override(&c.name).unwrap_or(c.level)
}

/// 送る BDS のコマンド（隠したものを除き、段は変えたもので絞る）
fn kept(level: Option<u8>, allow_cheats: bool) -> Vec<&'static BdsCommand> {
    let all = lobby_all();
    tree()
        .commands
        .iter()
        .filter(|c| !super::cmd_perms::is_hidden(&c.name))
        .filter(|c| all || (level.is_some_and(|l| level_of_cmd(c) <= l) && (allow_cheats || c.not_cheat()) && super::commands::implemented(&c.name)))
        .collect()
}

/// BDS のコマンドの表（初めて呼んだときに 1 回だけ読む）。
pub fn tree() -> &'static BdsTree {
    TREE.get_or_init(|| {
        let body = with_kds_rules(crate::data::vanilla().bds[&76].to_vec());
        let t = parse(body).expect("076_AvailableCommands.bin を読めない");
        eprintln!("karo-server: BDS のコマンド {} 個（実装済み {} 個を送る）", t.commands.len(), t.commands.iter().filter(|c| super::commands::implemented(&c.name)).count());
        t
    })
}

impl BdsTree {
    /// 列挙（名前で）の値の一覧。無い列挙なら空。
    pub fn enum_values(&self, name: &str) -> Vec<&str> {
        let Some(i) = self.enum_names.iter().position(|n| n == name) else { return vec![] };
        self.enums[i].iter().filter_map(|&v| self.values.get(v as usize).map(|s| s.as_str())).collect()
    }

    /// 欄の型（AvailableCommands の番号。0x200000 列挙・0x4000000 動的な列挙・0x1000000 単位つきの数）
    fn kind(&self, t: u32) -> Kind {
        let i = (t & 0xffff) as usize;
        if t & 0x4000000 != 0 {
            return Kind::Name;
        }
        if t & 0x1000000 != 0 {
            return Kind::Suffixed(self.suffixes.get(i).cloned().unwrap_or_default());
        }
        if t & 0x200000 != 0 {
            // パックが足せる名前（アイテム・ブロック・実体・効果など）は、語であることだけを見る（無い名前は各コマンドが断る）
            let open = ["Item", "Block", "EntityType", "Effect", "Enchant", "Biome", "features", "featuresTest", "featureRules", "featureRulesTest", "CommandName"];
            let v = self.enums.get(i).map(Vec::as_slice).unwrap_or(&[]);
            if v.is_empty() || self.enum_names.get(i).is_some_and(|n| open.contains(&n.as_str())) {
                return Kind::Name;
            }
            return Kind::Words(v.iter().filter_map(|&x| self.values.get(x as usize)).map(|x| x.to_ascii_lowercase()).collect());
        }
        match i {
            0 => Kind::Chain,
            17 => Kind::Path,
            1 => Kind::Int,
            3 => Kind::Float,
            4 => Kind::Rot,
            5 => Kind::WildInt,
            6 => Kind::Operator,
            7 => Kind::Compare,
            8 => Kind::Selector,
            10 => Kind::WildSelector,
            23 => Kind::Range,
            64 | 65 => Kind::Pos,
            68 | 70 => Kind::Rest,
            74 => Kind::Json,
            84 => Kind::States,
            90 => Kind::Command,
            _ => Kind::Name,
        }
    }

    /// 行の形を BDS の並びで確かめる。合わなければ、読めなかった語の位置。知らないコマンドは見ない。
    /// 形は合うが 32 ビットに入らない整数があれば、その数
    pub fn check(&self, line: &str) -> Result<Option<String>, usize> {
        super::cmd_syntax::BIG.with(|b| b.take());
        self.check_at(line, 0, 0).map(|_| super::cmd_syntax::BIG.with(|b| b.take()))
    }

    fn check_at(&self, line: &str, at: usize, depth: u32) -> Result<(), usize> {
        let b = line.as_bytes();
        let mut at = super::cmd_syntax::skip_ws(b, at);
        if b.get(at) == Some(&b'/') {
            at += 1;
        }
        let mut end = at;
        while end < b.len() && !b[end].is_ascii_whitespace() {
            end += 1;
        }
        let Some(&n) = self.by_name.get(&line[at..end].to_ascii_lowercase()) else { return Ok(()) };
        let shapes = self.shapes.get_or_init(|| self.commands.iter().map(|c| c.overloads.iter().map(|o| o.iter().map(|&(t, optional)| Param { kind: self.kind(t), optional }).collect()).collect()).collect());
        self.chain_at(line, end, &shapes[n], depth)
    }

    fn chain_at(&self, line: &str, at: usize, ovs: &[Vec<Param>], depth: u32) -> Result<(), usize> {
        // 入れ子が深い行は確かめない
        if depth > 64 {
            return Ok(());
        }
        super::cmd_syntax::any(line, at, ovs, &|i| self.chain_at(line, i, ovs, depth + 1), &|i| self.check_at(line, i, depth + 1))
    }

    /// 名前か別名から引く。
    pub fn get(&self, name: &str) -> Option<&BdsCommand> {
        self.by_name.get(name).map(|&i| &self.commands[i])
    }
}

/// BDS と同じく、権限・チート・実装の有無に関わらず全コマンドを段つきで送る（クライアントが隠す）。
/// 前は KARO_BDS_ENHANCER=1 のときだけだったが、本番は外の bds_enhancer で起こすので、いつもにした（12/8）
fn lobby_all() -> bool {
    true
}

/// その権限（0〜4）とチートの設定で使える、実装済みのコマンドだけの AvailableCommands（作ったら使い回す）。
pub fn packet_for(level: Option<u8>, allow_cheats: bool) -> Vec<u8> {
    packet_hiding(level, allow_cheats, &Default::default())
}

/// packet_for から、その人に見せない独自コマンド（karo.commands.setHidden。名前空間つきの名前）を除いた形。除く物があるときは使い回さない
pub fn packet_hiding(level: Option<u8>, allow_cheats: bool, hidden: &std::collections::BTreeSet<String>) -> Vec<u8> {
    if !hidden.is_empty() {
        let custom = CUSTOM.lock().unwrap();
        if !custom.is_empty_all() {
            return with_custom(level, allow_cheats, &custom, hidden);
        }
    }
    let g = super::cmd_perms::generation();
    let key = if lobby_all() { (99, true, g) } else { (level.map(|l| l + 1).unwrap_or(0), allow_cheats, g) };
    let cache = BUILT.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(p) = cache.lock().unwrap().get(&key) {
        return p.clone();
    }
    {
        let custom = CUSTOM.lock().unwrap();
        if !custom.is_empty_all() {
            let p = with_custom(level, allow_cheats, &custom, hidden);
            cache.lock().unwrap().insert(key, p.clone());
            return p;
        }
    }
    let t = tree();
    let keep = kept(level, allow_cheats);
    let mut w = Writer::new();
    crate::proto::batch::write_header(&mut w, 76);
    w.bytes(&t.body[t.head.clone()]);
    // BDS に無い独自のコマンド（引数なし・誰でも・チート不要）
    let extra: &[(&str, &str)] = if level.is_some() { &[("tps", "サーバーの TPS と 1 tick の重さを見る"), ("ping", "ping を測る（運営は全員）")] } else { &[] };
    w.varu32((keep.len() + extra.len() + 1) as u32);
    for c in keep {
        write_cmd(&mut w, t, c);
    }
    for (name, desc) in extra {
        w.string(name).string(desc).u16(0x80).string("any").u32(u32::MAX).varu32(0);
        // 引数なしの形 1 つ
        w.varu32(1).bool(false).varu32(0);
    }
    write_karocmd(&mut w);
    w.bytes(&t.body[t.tail.clone()]);
    let p = w.into_inner();
    cache.lock().unwrap().insert(key, p.clone());
    p
}

// ---- スクリプトの独自コマンド（customCommandRegistry）----
// BDS 1.26.66 で撮って確かめた形（PLAN の ScriptAPI の節）:
// - 別名の列挙「<名前>CommandAliases」= [名前空間つき, 名前空間なし]。flags は cheatsRequired: false のときだけ 0x80（既定はチートが要る）。
// - 引数の型: Integer 0x100001・Float 0x100003・Boolean 0x300000|列挙「Boolean」・Location 0x100040・PlayerSelector/EntitySelector 0x100008・
//   String 0x100038・BlockType 0x300000|「Block」（options 2）・ItemType 0x300000|「Item」（options 2）・EntityType 0x300000|「EntityType」・
//   Enum 0x4100000|動的な列挙の番号（registerEnum したものは動的な列挙として後ろへ足す）。引数の名前は名前空間を外す。
//   重ね（overload）は 1 つ、チェーンなし。

pub struct CustomParam {
    pub name: String,
    /// CustomCommandParamType の名前
    pub kind: String,
    pub enum_name: Option<String>,
    pub optional: bool,
}

pub struct CustomCmd {
    pub name: String,
    pub desc: String,
    /// 0 any 〜 4 owner
    pub level: u8,
    pub cheats: bool,
    pub params: Vec<CustomParam>,
}

/// パックの番号 → (コマンド, 列挙)
type CustomPacks = std::collections::BTreeMap<usize, (Vec<CustomCmd>, Vec<(String, Vec<String>)>)>;

static CUSTOM: Mutex<CustomPacks> = Mutex::new(std::collections::BTreeMap::new());

trait CustomEmpty {
    fn is_empty_all(&self) -> bool;
}
impl CustomEmpty for CustomPacks {
    fn is_empty_all(&self) -> bool {
        self.values().all(|p| p.0.is_empty() && p.1.is_empty())
    }
}

/// パックの独自コマンドを置き換える（スクリプトの startup のあと）。作った AvailableCommands は作り直す
pub fn set_custom(pack: usize, cmds: Vec<CustomCmd>, enums: Vec<(String, Vec<String>)>) {
    CUSTOM.lock().unwrap().insert(pack, (cmds, enums));
    if let Some(c) = BUILT.get() {
        c.lock().unwrap().clear();
    }
}

/// 登録した列挙（registerEnum）の今の値
pub fn custom_enum(name: &str) -> Option<Vec<String>> {
    CUSTOM.lock().unwrap().values().flat_map(|p| p.1.iter()).find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

/// 登録した列挙の値を全員分入れ替える（karo.commands.setEnumForAll）。無ければ None・同じ値なら Some(false)
pub fn set_custom_enum(name: &str, values: &[String]) -> Option<bool> {
    let mut g = CUSTOM.lock().unwrap();
    let e = g.values_mut().flat_map(|p| p.1.iter_mut()).find(|(n, _)| n == name)?;
    if e.1 == values {
        return Some(false);
    }
    e.1 = values.to_vec();
    if let Some(c) = BUILT.get() {
        c.lock().unwrap().clear();
    }
    Some(true)
}

/// 独自コマンドがあるか（名前空間つきの名前）
pub fn has_custom(name: &str) -> bool {
    CUSTOM.lock().unwrap().values().flat_map(|p| p.0.iter()).any(|c| c.name == name)
}

fn level_name(l: u8) -> &'static str {
    ["any", "gamedirectors", "admin", "host", "owner"][l.min(4) as usize]
}

fn param_type(t: &BdsTree, p: &CustomParam, soft: &[(&String, &Vec<String>)]) -> (u32, u8) {
    let enum_idx = |n: &str| t.enum_names.iter().position(|x| x == n).map(|i| i as u32).unwrap_or(0);
    match p.kind.as_str() {
        "Integer" => (0x100001, 0),
        "Float" => (0x100003, 0),
        "Boolean" => (0x300000 | enum_idx("Boolean"), 0),
        "Location" => (0x100040, 0),
        "PlayerSelector" | "EntitySelector" => (0x100008, 0),
        "BlockType" => (0x300000 | enum_idx("Block"), 2),
        "ItemType" => (0x300000 | enum_idx("Item"), 2),
        "EntityType" => (0x300000 | enum_idx("EntityType"), 0),
        "Enum" => {
            let en = p.enum_name.as_deref().unwrap_or(&p.name);
            match soft.iter().position(|(n, _)| n.as_str() == en) {
                Some(i) => (0x4100000 | (t.soft_count + i as u32), 0),
                None => (0x100038, 0),
            }
        }
        _ => (0x100038, 0),
    }
}

/// /karocmd（運営がコマンドを隠す・段を変える。gamedirectors＝オペレーター。引数は文字 3 つ、後ろ 2 つは省ける）
fn write_karocmd(w: &mut Writer) {
    w.string("karocmd").string("コマンドを隠す・使える段を変える（運営）").u16(0x80).string("gamedirectors").u32(u32::MAX).varu32(0);
    w.varu32(1).bool(false).varu32(3);
    w.string("action").u32(0x100038).bool(false).u8(0);
    w.string("command").u32(0x100038).bool(true).u8(0);
    w.string("level").u32(0x100038).bool(true).u8(0);
}

fn with_custom(level: Option<u8>, allow_cheats: bool, custom: &CustomPacks, hidden: &std::collections::BTreeSet<String>) -> Vec<u8> {
    let all = lobby_all();
    let t = tree();
    let keep = kept(level, allow_cheats);
    let cmds: Vec<&CustomCmd> = custom.values().flat_map(|p| p.0.iter()).filter(|c| all || (level.is_some_and(|l| c.level <= l) && (allow_cheats || !c.cheats))).filter(|c| !hidden.contains(&c.name)).collect();
    let soft: Vec<(&String, &Vec<String>)> = custom.values().flat_map(|p| p.1.iter().map(|(n, v)| (n, v))).collect();
    // 値と別名の列挙を足す
    let mut values = t.values.clone();
    let mut vidx: HashMap<String, u32> = HashMap::new();
    for (i, v) in values.iter().enumerate() {
        vidx.entry(v.clone()).or_insert(i as u32);
    }
    let mut alias_enums: Vec<(String, [u32; 2])> = vec![];
    for c in &cmds {
        let short = c.name.split_once(':').map(|(_, b)| b).unwrap_or(&c.name);
        let mut ab = [0u32; 2];
        for (k, s) in [c.name.as_str(), short].into_iter().enumerate() {
            ab[k] = *vidx.entry(s.to_string()).or_insert_with(|| {
                values.push(s.to_string());
                values.len() as u32 - 1
            });
        }
        alias_enums.push((format!("{}CommandAliases", c.name), ab));
    }
    let base_enums = t.enum_names.len() as u32;
    let mut w = Writer::new();
    crate::proto::batch::write_header(&mut w, 76);
    w.varu32(values.len() as u32);
    for v in &values {
        w.string(v);
    }
    w.bytes(&t.body[t.mid.clone()]);
    w.varu32(base_enums + alias_enums.len() as u32);
    w.bytes(&t.body[t.enums_raw.clone()]);
    for (n, idx) in &alias_enums {
        w.string(n).varu32(2).u32(idx[0]).u32(idx[1]);
    }
    w.bytes(&t.body[t.chained_enums.clone()]);
    let extra0: &[(&str, &str)] = if level.is_some() { &[("tps", "サーバーの TPS と 1 tick の重さを見る"), ("ping", "ping を測る（運営は全員）")] } else { &[] };
    // アドオンが同じ名前（makecountry:ping の別名 ping など）を持つなら、そちらを出して重ねない
    let extra: Vec<&(&str, &str)> = extra0.iter().filter(|(n, _)| !cmds.iter().any(|c| c.name.split_once(':').map(|(_, b)| b).unwrap_or(&c.name) == *n)).collect();
    w.varu32((keep.len() + extra.len() + cmds.len() + 1) as u32);
    for c in keep {
        write_cmd(&mut w, t, c);
    }
    write_karocmd(&mut w);
    for (name, desc) in extra {
        w.string(name).string(desc).u16(0x80).string("any").u32(u32::MAX).varu32(0);
        w.varu32(1).bool(false).varu32(0);
    }
    for (k, c) in cmds.iter().enumerate() {
        w.string(&c.name).string(&c.desc).u16(if c.cheats { 0 } else { 0x80 }).string(level_name(c.level)).u32(base_enums + k as u32).varu32(0);
        w.varu32(1).bool(false).varu32(c.params.len() as u32);
        for p in &c.params {
            let (ty, opts) = param_type(t, p, &soft);
            let name = p.name.split_once(':').map(|(_, b)| b).unwrap_or(&p.name);
            w.string(name).u32(ty).bool(p.optional).u8(opts);
        }
    }
    w.varu32(t.soft_count + soft.len() as u32);
    w.bytes(&t.body[t.soft_raw.clone()]);
    for (n, vals) in &soft {
        w.string(n).varu32(vals.len() as u32);
        for v in vals.iter() {
            w.string(v);
        }
    }
    w.bytes(&t.body[t.constraints.clone()]);
    w.into_inner()
}

#[cfg(test)]
mod tests {
    #[test]
    fn bds_tree() {
        let t = super::tree();
        assert!(t.commands.len() >= 80, "{}", t.commands.len());
        assert!(t.get("tp").is_some_and(|c| c.name == "teleport"));
        assert!(t.get("list").is_some_and(|c| c.level == 0 && c.not_cheat()));
        assert!(t.get("gamemode").is_some_and(|c| c.level == 1 && !c.not_cheat()));
        // 全部を残せば元と同じバイト列になる
        let mut w = crate::proto::io::Writer::new();
        w.bytes(&t.body[t.head.clone()]);
        w.varu32(t.commands.len() as u32);
        for c in &t.commands {
            w.bytes(&t.body[c.raw.clone()]);
        }
        w.bytes(&t.body[t.tail.clone()]);
        assert_eq!(w.into_inner(), t.body);
        // 分けて読んだ部分をつなぐと同じ
        let mut w = crate::proto::io::Writer::new();
        w.varu32(t.values.len() as u32);
        for v in &t.values {
            w.string(v);
        }
        w.bytes(&t.body[t.mid.clone()]);
        w.varu32(t.enum_names.len() as u32);
        w.bytes(&t.body[t.enums_raw.clone()]);
        w.bytes(&t.body[t.chained_enums.clone()]);
        assert_eq!(w.into_inner(), t.body[t.head.clone()]);
        let mut w = crate::proto::io::Writer::new();
        w.varu32(t.soft_count);
        w.bytes(&t.body[t.soft_raw.clone()]);
        w.bytes(&t.body[t.constraints.clone()]);
        assert_eq!(w.into_inner(), t.body[t.tail.clone()]);
    }
}
#[cfg(test)]
mod kds_rule_tests {
    #[test]
    fn gamerule_enum_has_kds_rules() {
        let t = super::tree();
        let e = t.enum_values("BoolGameRule");
        for r in crate::game::survival::KDS_ONLY_RULES {
            assert!(e.contains(&r), "{r} が BoolGameRule に無い");
        }
        assert!(e.contains(&"keepInventory") || e.iter().any(|x| x.eq_ignore_ascii_case("keepinventory")));
    }
}
