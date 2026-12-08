//! Java のコマンドの補完: 統合版へ送る AvailableCommands（game/commands.rs の packet。実装済み・権限・チート・スクリプトの独自コマンドで絞ったもの）
//! をそのまま読み、Java の brigadier の木（COMMANDS）に組み直す。
//! - 木は「コマンド名（literal）＋ 残り全部の文字 1 つ（brigadier:string greedy・サーバーに聞く）」だけ。
//!   Java の型に当てると統合版の書き方（@e[r=5,c=1]・~~~・10L・空白つき名前）をクライアントが断って送れないので、
//!   引数はクライアントでは何も確かめず、統合版と同じサーバーのコマンド処理が読む。
//! - 引数の型（BDS 1.26.66 の番号）は補完のために読む: 対象 8/10 → @a など・人の名前、列挙 → その値、
//!   多い列挙（Item・Block・EntityType など）と動的な列挙もその値。座標は 3 語・残り全部の型はそこで終わり。
//! - サーバーに聞く補完（COMMAND_SUGGESTION）は、打った文を統合版の重ね（overload）に当てて、その引数の候補を返す。
use super::codec::{R, W};
use super::data::JavaData;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SMALL_ENUM: usize = 32;

#[derive(Clone, PartialEq)]
enum Kind {
    Int,
    Float,
    Word,
    Phrase,
    Greedy,
    BlockPos,
    Vec3,
    Target,
    Enum(Vec<String>),
    Big(Vec<String>),
}

#[allow(dead_code)]
struct Param {
    name: String,
    kind: Kind,
    optional: bool,
}

struct Cmd {
    name: String,
    aliases: Vec<String>,
    overloads: Vec<Vec<Param>>,
}

struct Rd<'a> {
    b: &'a [u8],
    o: usize,
}

impl Rd<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.b.get(self.o)?;
        self.o += 1;
        Some(v)
    }
    fn vu(&mut self) -> Option<u32> {
        let (mut r, mut s) = (0u32, 0u32);
        loop {
            let x = self.u8()?;
            r |= ((x & 0x7f) as u32).checked_shl(s)?;
            s += 7;
            if x < 0x80 {
                return Some(r);
            }
            if s > 35 {
                return None;
            }
        }
    }
    fn u16(&mut self) -> Option<u16> {
        let v = u16::from_le_bytes(self.b.get(self.o..self.o + 2)?.try_into().ok()?);
        self.o += 2;
        Some(v)
    }
    fn u32(&mut self) -> Option<u32> {
        let v = u32::from_le_bytes(self.b.get(self.o..self.o + 4)?.try_into().ok()?);
        self.o += 4;
        Some(v)
    }
    fn s(&mut self) -> Option<String> {
        let n = self.vu()? as usize;
        let v = String::from_utf8_lossy(self.b.get(self.o..self.o + n)?).into_owned();
        self.o += n;
        Some(v)
    }
}

/// AvailableCommands（頭つき）→ コマンドの並び
fn parse(pkt: &[u8]) -> Option<Vec<Cmd>> {
    let mut hr = crate::proto::io::Reader::new(pkt);
    crate::proto::batch::read_header(&mut hr).ok()?;
    let mut r = Rd { b: pkt, o: hr.off };
    let mut values = vec![];
    for _ in 0..r.vu()? {
        values.push(r.s()?);
    }
    for _ in 0..r.vu()? {
        r.s()?;
    }
    for _ in 0..r.vu()? {
        r.s()?;
    }
    let mut enums: Vec<Vec<String>> = vec![];
    for _ in 0..r.vu()? {
        r.s()?;
        let n = r.vu()?;
        let mut v = vec![];
        for _ in 0..n {
            let i = r.u32()? as usize;
            v.push(values.get(i).cloned().unwrap_or_default());
        }
        enums.push(v);
    }
    for _ in 0..r.vu()? {
        r.s()?;
        for _ in 0..r.vu()? {
            r.vu()?;
            r.vu()?;
        }
    }
    struct Raw {
        name: String,
        alias: u32,
        overloads: Vec<Vec<(String, u32, bool)>>,
    }
    let mut raw = vec![];
    for _ in 0..r.vu()? {
        let name = r.s()?;
        r.s()?;
        r.u16()?;
        r.s()?;
        let alias = r.u32()?;
        for _ in 0..r.vu()? {
            r.u32()?;
        }
        let mut ov = vec![];
        for _ in 0..r.vu()? {
            r.u8()?;
            let mut ps = vec![];
            for _ in 0..r.vu()? {
                let pn = r.s()?;
                let t = r.u32()?;
                let opt = r.u8()? != 0;
                r.u8()?;
                ps.push((pn, t, opt));
            }
            ov.push(ps);
        }
        raw.push(Raw { name, alias, overloads: ov });
    }
    let mut soft: Vec<Vec<String>> = vec![];
    for _ in 0..r.vu()? {
        r.s()?;
        let mut v = vec![];
        for _ in 0..r.vu()? {
            v.push(r.s()?);
        }
        soft.push(v);
    }
    let kind = |t: u32| -> Kind {
        if t & 0x8000000 != 0 {
            return Kind::Greedy; // execute のチェーン
        }
        if t & 0x4000000 != 0 {
            return Kind::Big(soft.get((t & 0xffff) as usize).cloned().unwrap_or_default());
        }
        if t & 0x1000000 != 0 {
            return Kind::Word; // 後ろに文字（10L など）
        }
        if t & 0x200000 != 0 {
            let v = enums.get((t & 0xffff) as usize).cloned().unwrap_or_default();
            return if v.len() <= SMALL_ENUM { Kind::Enum(v) } else { Kind::Big(v) };
        }
        match t & 0xffff {
            1 => Kind::Int,
            3 => Kind::Float,
            8 | 10 => Kind::Target,
            0x11 | 0x38 | 0x56 => Kind::Phrase,
            0x40 => Kind::BlockPos,
            0x41 => Kind::Vec3,
            0x44 | 0x46 | 0x4a | 0x54 | 0x5a => Kind::Greedy,
            _ => Kind::Word,
        }
    };
    Some(
        raw.into_iter()
            .map(|c| {
                let mut aliases: Vec<String> = enums.get(c.alias as usize).cloned().unwrap_or_default();
                aliases.retain(|a| *a != c.name);
                aliases.dedup();
                Cmd { overloads: c.overloads.into_iter().map(|ps| ps.into_iter().map(|(name, t, optional)| Param { name, kind: kind(t), optional }).collect()).collect(), name: c.name, aliases }
            })
            .collect(),
    )
}

// ---- brigadier の木 ----

struct Node {
    flags: u8,
    children: Vec<usize>,
    redirect: Option<usize>,
    name: String,
    /// parser の番号と中身
    parser: Option<(i32, Vec<u8>)>,
    ask: bool,
}

fn parser_of(k: &Kind) -> (i32, Vec<u8>) {
    // 26.3 の ArgumentTypeInfos の番号: 1 float・3 integer・5 string（0 1 語・1 引用・2 残り全部）・8 block_pos・10 vec3
    match k {
        Kind::Int => (3, vec![0]),
        Kind::Float => (1, vec![0]),
        Kind::BlockPos => (8, vec![]),
        Kind::Vec3 => (10, vec![]),
        Kind::Greedy => (5, vec![2]),
        Kind::Phrase | Kind::Target => (5, vec![1]),
        _ => (5, vec![0]),
    }
}

fn child(nodes: &mut Vec<Node>, at: usize, name: &str, literal: bool, k: &Kind) -> usize {
    let parser = (!literal).then(|| parser_of(k));
    for &c in &nodes[at].children {
        let n = &nodes[c];
        if n.name == name && (n.flags & 3 == 1) == literal && n.parser == parser {
            return c;
        }
    }
    // 同じ名前で違う型の引数は名前を変える（兄弟の名前は 1 つずつ）
    let mut nm = name.to_string();
    while !literal && nodes[at].children.iter().any(|&c| nodes[c].name == nm) {
        nm.push('_');
    }
    nodes.push(Node { flags: if literal { 1 } else { 2 }, children: vec![], redirect: None, name: nm, parser, ask: matches!(k, Kind::Target | Kind::Big(_)) });
    let i = nodes.len() - 1;
    nodes[at].children.push(i);
    i
}

fn build(cmds: &[Cmd], data: &JavaData) -> W {
    let mut nodes = vec![Node { flags: 0, children: vec![], redirect: None, name: String::new(), parser: None, ask: false }];
    for c in cmds {
        // 引数は「残り全部」1 つ（サーバーに聞く補完）。Java の型（entity・vec3・1 語など）に当てると
        // 統合版の書き方（@e[r=5,c=1]・~~~・10L・空白つき名前）を Java のクライアントが断って送れない（12/7 実機）。
        // 読むのは統合版と同じサーバーのコマンド処理なので、クライアントでは何も弾かない。
        let at = child(&mut nodes, 0, &c.name, true, &Kind::Word);
        nodes[at].flags |= 0x04;
        if c.overloads.iter().any(|o| !o.is_empty()) {
            let a = child(&mut nodes, at, "args", false, &Kind::Greedy);
            nodes[a].flags |= 0x04;
            nodes[a].ask = true;
        }
        for a in &c.aliases {
            if a.contains(' ') || nodes[0].children.iter().any(|&x| nodes[x].name == *a) {
                continue;
            }
            let ex = nodes[at].flags & 0x04;
            nodes.push(Node { flags: 1 | 0x08 | ex, children: vec![], redirect: Some(at), name: a.clone(), parser: None, ask: false });
            let i = nodes.len() - 1;
            nodes[0].children.push(i);
        }
    }
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_COMMANDS"));
    w.varint(nodes.len() as i32);
    for n in &nodes {
        w.u8(n.flags | if n.ask { 0x10 } else { 0 });
        w.varint(n.children.len() as i32);
        for &c in &n.children {
            w.varint(c as i32);
        }
        if let Some(r) = n.redirect {
            w.varint(r as i32);
        }
        if n.flags & 3 != 0 {
            w.string(&n.name);
        }
        if let Some((id, props)) = &n.parser {
            w.varint(*id);
            w.0.extend_from_slice(props);
        }
        if n.ask {
            w.string("minecraft:ask_server");
        }
    }
    w.varint(0);
    w
}

struct Cache {
    /// 統合版のパケットの指紋 → (コマンド, Java のパケット)
    built: HashMap<u64, (std::sync::Arc<Vec<Cmd>>, Vec<u8>)>,
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn hash(b: &[u8]) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for x in b {
        h = (h ^ *x as u64).wrapping_mul(1099511628211);
    }
    h ^ b.len() as u64
}

/// その人の権限・チートの COMMANDS（作ったら使い回す）と、統合版のパケットの指紋
pub(crate) fn packet(data: &JavaData, perm: crate::config::Permission, allow_cheats: bool) -> (Vec<u8>, u64) {
    let bed = crate::game::commands::packet(perm, allow_cheats);
    let h = hash(&bed);
    let cache = CACHE.get_or_init(|| Mutex::new(Cache { built: HashMap::new() }));
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, p)) = g.built.get(&h) {
        return (p.clone(), h);
    }
    let cmds = parse(&bed).unwrap_or_default();
    let p = build(&cmds, data).finish();
    if g.built.len() > 16 {
        g.built.clear();
    }
    g.built.insert(h, (std::sync::Arc::new(cmds), p.clone()));
    (p, h)
}

/// 人の名前（補完の候補。入っている人が変わったときだけ入れ替える）
pub(crate) fn names_for(key: u64, sessions: &HashMap<crate::nethernet::server::ConnId, crate::game::session::Session>) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static KEY: AtomicU64 = AtomicU64::new(u64::MAX);
    if KEY.swap(key, Ordering::Relaxed) == key {
        return;
    }
    let mut v: Vec<String> = sessions.values().filter(|o| o.state == crate::game::session::State::InGame).map(|o| o.identity.display_name.clone()).collect();
    v.sort();
    *NAMES.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

/// 打った文を語に分ける（引用の中の空白は分けない）。(始まりの位置（文字）, 語)
fn tokens(s: &str) -> Vec<(usize, String)> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut start = 0usize;
    let mut q = false;
    for (i, ch) in s.chars().enumerate() {
        if ch == '"' {
            q = !q;
        }
        if ch == ' ' && !q {
            out.push((start, std::mem::take(&mut cur)));
            start = i + 1;
        } else {
            cur.push(ch);
        }
    }
    out.push((start, cur));
    out
}

/// COMMAND_SUGGESTION（取引の番号・打った文）→ COMMAND_SUGGESTIONS
pub(crate) fn suggest(data: &JavaData, hash_of: u64, r: &mut R) -> std::io::Result<Option<W>> {
    let id = r.varint()?;
    let text = r.string()?;
    let cmds = {
        let Some(c) = CACHE.get() else { return Ok(None) };
        let g = c.lock().unwrap_or_else(|e| e.into_inner());
        let Some((c, _)) = g.built.get(&hash_of) else { return Ok(None) };
        c.clone()
    };
    let body = text.strip_prefix('/').unwrap_or(&text);
    let off = text.chars().count() - body.chars().count();
    let tk = tokens(body);
    if tk.len() < 2 {
        return Ok(None);
    }
    // 引数は 1 つの「残り全部」なので、Java のクライアントは引数の頭から聞いてくる（範囲はこちらで最後の語にする）
    let name = tk[0].1.to_ascii_lowercase();
    let Some(cmd) = cmds.iter().find(|c| c.name == name || c.aliases.iter().any(|a| *a == name)) else { return Ok(None) };
    let last = tk.len() - 1;
    let partial = tk[last].1.trim_start_matches('"').to_ascii_lowercase();
    let mut cands: Vec<String> = vec![];
    for o in &cmd.overloads {
        let mut i = 1usize;
        for p in o {
            let width = match p.kind {
                Kind::BlockPos | Kind::Vec3 => 3,
                Kind::Greedy => usize::MAX / 2,
                _ => 1,
            };
            if last < i + width {
                if last == i || width == 1 {
                    match &p.kind {
                        Kind::Big(v) | Kind::Enum(v) => cands.extend(v.iter().filter(|x| !x.is_empty() && !x.contains(' ')).cloned()),
                        Kind::Target => {
                            cands.extend(["@a", "@p", "@r", "@s", "@e"].iter().map(|s| s.to_string()));
                            for n in NAMES.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                                cands.push(if n.contains(' ') { format!("\"{n}\"") } else { n.clone() });
                            }
                        }
                        _ => {}
                    }
                }
                break;
            }
            // 打ち終えた語が列挙に合わなければ、この重ねではない
            let tok = tk[i].1.to_ascii_lowercase();
            let fits = match &p.kind {
                Kind::Enum(v) | Kind::Big(v) => v.iter().any(|x| x.eq_ignore_ascii_case(&tok)),
                Kind::Int => tok.parse::<i64>().is_ok(),
                _ => true,
            };
            if !fits {
                break;
            }
            i += width;
        }
    }
    cands.sort();
    cands.dedup();
    cands.retain(|c| c.to_ascii_lowercase().trim_start_matches('"').starts_with(&partial) || c.to_ascii_lowercase().trim_start_matches("minecraft:").starts_with(&partial));
    cands.truncate(200);
    let start = off + tk[last].0;
    let len = tk[last].1.chars().count();
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_COMMAND_SUGGESTIONS"));
    w.varint(id).varint(start as i32).varint(len as i32).varint(cands.len() as i32);
    for c in &cands {
        w.string(c).bool(false);
    }
    Ok(Some(w))
}
