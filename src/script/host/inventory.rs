//! N.* の 持ち物・アイテム（C 担当）。登録は host/mod.rs の PARTS。JS 側は js/api/20-inventory.js。
//!
//! - アイテム 1 つは JS では `_d`（item_json の形）。NBT のうち JS が直す所（名前・説明文・耐久・エンチャント・動的プロパティ・
//!   ロック・死んでも残る・置ける/壊せる・色）は欄に分け、ほかは "x"（LittleEndian NBT の 16 進）のまま持ち回る（本・花火・旗などを落とさない）。
//! - 入れ物は (kind, owner): 0 プレイヤーの持ち物 36・1 防具 4・2 左手 1・3 ブロックの入れ物（owner = "次元 x y z"）・4 モブの手 1・5 プレイヤーのカーソル（UI の 0 番）。

use super::*;
use crate::game::inventory::{window, Inv};
use crate::game::items::Stack;
use crate::proto::nbt::Enc;
use std::collections::HashMap;

// ---- アイテム ⇔ JSON ----

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn str_list(v: Option<&Nbt>) -> Vec<String> {
    match v {
        Some(Nbt::List(_, l)) => l.iter().filter_map(|v| if let Nbt::String(s) = v { Some(s.clone()) } else { None }).collect(),
        _ => vec![],
    }
}

/// JS で欄に分ける NBT の鍵（ほかは "x" へ）
const OWN_KEYS: &[&str] = &["display", "Damage", "karo_dp", "minecraft:item_lock", "minecraft:keep_on_death", "ench", "CanPlaceOn", "CanDestroy", "Unbreakable", "customColor", "pages", "author", "title", "generation", "xuid"];

/// 持ち物の 1 つ → JS の ItemStack の中身（20-inventory.js の ItemStack._from）
pub(super) fn item_json(w: &W, s: &Stack) -> serde_json::Value {
    item_json_t(&w.shared.tables, s)
}

pub(super) fn item_json_t(t: &crate::game::items::Tables, s: &Stack) -> serde_json::Value {
    item_json_in(t, s, None)
}

/// item_json を JSON の文字で返す。karo_dp（アドオンの値・Earth では長い）は読み直して書き直さず、そのまま差し込む
/// （正しい JSON かだけを割り当てなしで確かめる）。c_get のように毎 tick 何百回も呼ぶ所で使う
pub(super) fn item_json_str(w: &W, s: &Stack) -> String {
    let mut dp: Option<&str> = None;
    let j = item_json_in(&w.shared.tables, s, Some(&mut dp));
    let mut out = j.to_string();
    if let Some(dp) = dp.filter(|d| serde_json::from_str::<serde::de::IgnoredAny>(d).is_ok()) {
        // j はいつもオブジェクトで、"t" などが入っているので最後の } の前に足せる
        out.pop();
        out.push_str(",\"dp\":");
        out.push_str(dp);
        out.push('}');
    }
    out
}

fn item_json_in<'a>(t: &crate::game::items::Tables, s: &'a Stack, mut raw_dp: Option<&mut Option<&'a str>>) -> serde_json::Value {
    let name = t.name(s.id).to_string();
    let info = t.by_name(&name);
    let mut j = serde_json::json!({ "t": name, "n": s.count, "max": info.map(|i| i.max_count).unwrap_or(64) });
    if s.meta != 0 {
        j["m"] = s.meta.into();
    }
    let Some(nbt) = &s.nbt else { return j };
    // BDS の品の動的プロパティが移っていない物（stack_from_nbt を通らずに来た物）: 写しで移してから見せる（item_dp.rs）
    if nbt.get(crate::game::item_dp::BDS_KEY).is_some() {
        let mut c = s.clone();
        if let Some(n) = &mut c.nbt {
            crate::game::item_dp::adopt(n);
        }
        return item_json_in(t, &c, None);
    }
    let mut rest = Compound::new();
    for (k, v) in &nbt.0 {
        match k.as_str() {
            "display" => {
                if let Nbt::Compound(d) = v {
                    if let Some(n) = d.str("Name") {
                        j["name"] = n.into();
                    }
                    let lore = str_list(d.get("Lore"));
                    if !lore.is_empty() {
                        j["lore"] = lore.into();
                    }
                    // 名前・説明文のほか（色など）は残す
                    let other: Vec<_> = d.0.iter().filter(|(k, _)| k != "Name" && k != "Lore").cloned().collect();
                    if !other.is_empty() {
                        rest.insert("display", Nbt::Compound(Compound(other)));
                    }
                }
            }
            "Damage" => j["dmg"] = nbt.int("Damage").unwrap_or(0).into(),
            "karo_dp" => {
                if let Nbt::String(dp) = v {
                    if let Some(r) = raw_dp.as_deref_mut() {
                        *r = Some(dp.as_str());
                    } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(dp) {
                        j["dp"] = v;
                    }
                }
            }
            "minecraft:item_lock" => match nbt.int(k) {
                Some(1) => j["lock"] = "slot".into(),
                Some(2) => j["lock"] = "inventory".into(),
                _ => {}
            },
            "minecraft:keep_on_death" => {
                if nbt.int(k) == Some(1) {
                    j["keep"] = true.into();
                }
            }
            "ench" => {
                let l: Vec<serde_json::Value> = crate::game::enchant::list(s).into_iter().map(|(id, lvl)| serde_json::json!([id, lvl])).collect();
                if !l.is_empty() {
                    j["ench"] = l.into();
                }
            }
            "CanPlaceOn" => j["place"] = str_list(Some(v)).into(),
            "CanDestroy" => j["destroy"] = str_list(Some(v)).into(),
            "Unbreakable" => j["unb"] = (nbt.int(k).unwrap_or(0) != 0).into(),
            "customColor" => j["color"] = nbt.int(k).unwrap_or(0).into(),
            // 本（書き込める本・署名した本）: book = {pages: [文字…], author, title, generation, xuid}
            "pages" => {
                let pages: Vec<String> = match v {
                    Nbt::List(_, l) => l.iter().map(|p| if let Nbt::Compound(c) = p { c.str("text").unwrap_or("").to_string() } else { String::new() }).collect(),
                    _ => vec![],
                };
                j["book"]["pages"] = pages.into();
            }
            "author" | "title" | "xuid" => j["book"][k.as_str()] = nbt.str(k).unwrap_or("").into(),
            "generation" => j["book"]["generation"] = nbt.int(k).unwrap_or(0).into(),
            _ => {
                rest.insert(k.clone(), v.clone());
            }
        }
    }
    if !rest.0.is_empty() {
        j["x"] = hex(&crate::proto::nbt::to_bytes(Enc::LittleEndian, &rest)).into();
    }
    j
}

/// item_from_json（ほかの host/*.rs から）
pub(super) fn item_from_json_pub(w: &W, j: &serde_json::Value) -> Option<Stack> {
    item_from_json(w, j)
}

/// JS の ItemStack の中身 → 持ち物の 1 つ
pub(super) fn item_from_json(w: &W, j: &serde_json::Value) -> Option<Stack> {
    item_from_json_t(&w.shared.tables, j)
}

pub(super) fn item_from_json_t(t: &crate::game::items::Tables, j: &serde_json::Value) -> Option<Stack> {
    let name = j["t"].as_str()?;
    let info = t.by_name(name)?;
    let count = j["n"].as_u64().unwrap_or(1).clamp(1, 255) as u8;
    let meta = j["m"].as_u64().unwrap_or(0) as u32;
    let mut nbt = j["x"]
        .as_str()
        .and_then(unhex)
        .and_then(|b| crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&b), Enc::LittleEndian).ok())
        .unwrap_or_default();
    nbt.0.retain(|(k, _)| !OWN_KEYS.contains(&k.as_str()) || k == "display");
    let mut display = match nbt.get("display") {
        Some(Nbt::Compound(d)) => d.clone(),
        _ => Compound::new(),
    };
    nbt.0.retain(|(k, _)| k != "display");
    if let Some(n) = j["name"].as_str() {
        display.insert("Name", Nbt::String(n.to_string()));
    }
    if let Some(l) = j["lore"].as_array().filter(|l| !l.is_empty()) {
        display.insert("Lore", Nbt::List(8, l.iter().map(|x| Nbt::String(x.as_str().unwrap_or("").to_string())).collect()));
    }
    if !display.0.is_empty() {
        nbt.insert("display", Nbt::Compound(display));
    }
    if let Some(d) = j["dmg"].as_i64().filter(|&d| d > 0) {
        nbt.insert("Damage", Nbt::Int(d as i32));
    }
    if let Some(dp) = j["dp"].as_object().filter(|o| !o.is_empty()) {
        nbt.insert("karo_dp", Nbt::String(serde_json::Value::Object(dp.clone()).to_string()));
    }
    match j["lock"].as_str() {
        Some("slot") => {
            nbt.insert("minecraft:item_lock", Nbt::Byte(1));
        }
        Some("inventory") => {
            nbt.insert("minecraft:item_lock", Nbt::Byte(2));
        }
        _ => {}
    }
    if j["keep"].as_bool() == Some(true) {
        nbt.insert("minecraft:keep_on_death", Nbt::Byte(1));
    }
    if let Some(l) = j["ench"].as_array().filter(|l| !l.is_empty()) {
        let v = l
            .iter()
            .filter_map(|e| Some(Nbt::Compound(Compound::new().with("id", Nbt::Short(e[0].as_i64()? as i16)).with("lvl", Nbt::Short(e[1].as_i64()? as i16)))))
            .collect();
        nbt.insert("ench", Nbt::List(10, v));
    }
    for (k, key) in [("place", "CanPlaceOn"), ("destroy", "CanDestroy")] {
        if let Some(l) = j[k].as_array().filter(|l| !l.is_empty()) {
            nbt.insert(key, Nbt::List(8, l.iter().filter_map(|x| x.as_str().map(|s| Nbt::String(s.to_string()))).collect()));
        }
    }
    if j["unb"].as_bool() == Some(true) {
        nbt.insert("Unbreakable", Nbt::Byte(1));
    }
    if let Some(c) = j["color"].as_i64() {
        nbt.insert("customColor", Nbt::Int(c as i32));
    }
    let b = &j["book"];
    if let Some(pages) = b["pages"].as_array() {
        let l = pages.iter().map(|p| Nbt::Compound(Compound::new().with("photoname", Nbt::String(String::new())).with("text", Nbt::String(p.as_str().unwrap_or("").to_string())))).collect();
        nbt.insert("pages", Nbt::List(10, l));
    }
    for k in ["author", "title", "xuid"] {
        if let Some(x) = b[k].as_str() {
            nbt.insert(k, Nbt::String(x.to_string()));
        }
    }
    if let Some(g) = b["generation"].as_i64() {
        nbt.insert("generation", Nbt::Int(g as i32));
    }
    let block_rid = t.item_block(name, meta);
    Some(Stack { id: info.id, meta, count, block_rid, nbt: (!nbt.0.is_empty()).then_some(nbt), stack_id: 0 })
}

// ---- 入れ物 ----

/// 入れ物の場所
#[derive(Clone, Copy)]
enum Loc {
    Player(ConnId, Inv),
    Block(i32, [i32; 3]),
    MobHand(u64),
    /// スクリプトだけから見える、ブロックエンティティの中の物（ビーコン・書見台・模様入りの本棚・ジュークボックス。be_slots）
    BeSlots(i32, [i32; 3]),
    /// 乗り物・馬の持ち物（チェスト付きボート・トロッコ・馬・チェスト付きロバなど。mobs/ride.rs の inv）
    MobInv(u64),
}

fn loc(w: &W, kind: i32, owner: &str) -> Option<Loc> {
    match kind {
        0 => Some(Loc::Player(player_conn(w, owner)?, Inv::Main)),
        1 => Some(Loc::Player(player_conn(w, owner)?, Inv::Armor)),
        2 => Some(Loc::Player(player_conn(w, owner)?, Inv::Offhand)),
        3 => {
            let v: Vec<i32> = owner.split(' ').filter_map(|x| x.parse().ok()).collect();
            (v.len() == 4).then(|| Loc::Block(v[0], [v[1], v[2], v[3]]))
        }
        5 => Some(Loc::Player(player_conn(w, owner)?, Inv::Ui)),
        8 => {
            let v: Vec<i32> = owner.split(' ').filter_map(|x| x.parse().ok()).collect();
            (v.len() == 4).then(|| Loc::BeSlots(v[0], [v[1], v[2], v[3]]))
        }
        // エンダーチェスト（開いている間は窓の写しのほう。閉じるときに戻る）
        6 => {
            let cn = player_conn(w, owner)?;
            Some(Loc::Player(cn, if w.sessions.get(&cn)?.inv.ender_open { Inv::Opened } else { Inv::Ender }))
        }
        4 => match target(w, owner)? {
            Ent::Mob(r) => Some(Loc::MobHand(r)),
            _ => None,
        },
        7 => match target(w, owner)? {
            Ent::Mob(r) => crate::game::mobs::ride::script_inventory_size(w.ents.mobs.list.get(&r)?).map(|_| Loc::MobInv(r)),
            _ => None,
        },
        _ => None,
    }
}

/// スクリプトが読んだ入れ物の中身の写し（位置 → 読む前に控えたチャンクの番号・入れ物の場所（ラージチェストは 2 つ）・中身）。
/// tick をまたいで使う。チャンクが 1 つでも変わったら（ブロック・ブロックエンティティ・ホッパー・setblock・閉じたときの書き戻しは
/// どれも world::source の Edited を通る＝chunk_gen が進む）使わない。開いている人がいる入れ物・かまどなど（BlockWorld に読み込まれた物）は
/// 中身が BlockWorld にあるので覚えず、写しがあっても使う前に BlockWorld に無いことを確かめる。
/// （12/13 Earth: アドオンが毎 tick 入れ物を 1 マスずつ読み、そのたびにチャンクのブロックエンティティを全部読み直していた）
type Slots = std::rc::Rc<Vec<Option<Stack>>>;
struct BlockMemo {
    gens: Vec<(i32, i32, u64)>,
    parts: Vec<[i32; 3]>,
    items: Slots,
}
thread_local! {
    static BLOCK_READ: std::cell::RefCell<HashMap<(i32, [i32; 3]), BlockMemo>> = std::cell::RefCell::new(HashMap::new());
}
/// 写しの数の上限（超えたら全部捨てる）
const BLOCK_READ_CAP: usize = 4096;

/// KARO_BLOCK_READ_MEMO=0 で写しを使わない（毎回読む。比べる・戻す用）
fn block_memo_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_BLOCK_READ_MEMO").map(|v| v != "0").unwrap_or(true))
}

/// 入れ物の中身（読み込まれている入れ物か＝写しを覚えてよくないか、と入れ物の場所も返す）
fn read_block_uncached(w: &W, dim: i32, p: [i32; 3]) -> (Option<Vec<Option<Stack>>>, bool, Vec<[i32; 3]>) {
    let _d = crate::game::dim::enter(dim);
    let Some(c) = crate::game::blocks::place::Ctx::new(w.shared) else { return (None, false, vec![]) };
    let mut acc = crate::game::blocks::hopper::Acc::new(&c);
    let mut bw = w.shared.bw().lock().unwrap();
    let Some(cont) = acc.open(&mut bw, p) else { return (None, false, vec![]) };
    let items = cont.items.clone();
    let loaded = cont.is_loaded();
    let parts = cont.parts.clone();
    acc.close(&mut bw, &mut HashMap::new(), &mut crate::game::players::Outbox::new(), cont);
    (Some(items), loaded, parts)
}

/// 入れ物の中身（写しがあればそれ。Rc なので 1 マスだけ読むときに全部を写さない）
fn read_block(w: &W, dim: i32, p: [i32; 3]) -> Option<Slots> {
    use crate::world::source::chunk_gen;
    if !block_memo_on() {
        return read_block_uncached(w, dim, p).0.map(std::rc::Rc::new);
    }
    let hit = BLOCK_READ.with(|c| {
        let c = c.borrow();
        let m = c.get(&(dim, p))?;
        m.gens.iter().all(|&(cx, cz, g)| chunk_gen(dim, cx, cz) == g).then(|| (m.items.clone(), m.parts.clone()))
    });
    if let Some((v, parts)) = hit {
        let _d = crate::game::dim::enter(dim);
        let bw = w.shared.bw().lock().unwrap();
        if parts.iter().all(|q| !bw.is_loaded_part(*q)) {
            return Some(v);
        }
    }
    // 読む前にチャンクの番号を控える（ラージチェストの相手は隣のチャンクにありうる）。読んでいる間に変わったら次は読み直す
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let pre: [(i32, i32, u64); 5] = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].map(|(dx, dz)| (cx + dx, cz + dz, chunk_gen(dim, cx + dx, cz + dz)));
    let (v, loaded, parts) = read_block_uncached(w, dim, p);
    let v = v.map(std::rc::Rc::new);
    // 開いている人がいる・かまどなどは BlockWorld の中身が正で、プレイヤーの操作でチャンクを変えずに変わるので覚えない
    if loaded || v.is_none() || parts.is_empty() {
        return v;
    }
    let mut gens: Vec<(i32, i32, u64)> = vec![];
    for q in &parts {
        let k = (q[0] >> 4, q[2] >> 4);
        let Some(&(_, _, g)) = pre.iter().find(|e| (e.0, e.1) == k) else { return v };
        if !gens.iter().any(|e| (e.0, e.1) == k) {
            gens.push((k.0, k.1, g));
        }
    }
    BLOCK_READ.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= BLOCK_READ_CAP {
            c.clear();
        }
        c.insert((dim, p), BlockMemo { gens, parts, items: v.clone()? });
        Some(())
    });
    v
}

/// 中身を読むだけのとき（入れ物ブロックは写しをそのまま渡す）
fn read_view(w: &W, l: Loc) -> Option<Slots> {
    match l {
        Loc::Block(dim, p) => read_block(w, dim, p),
        _ => read_all(w, l).map(std::rc::Rc::new),
    }
}

fn read_all(w: &W, l: Loc) -> Option<Vec<Option<Stack>>> {
    match l {
        Loc::Player(cn, inv) => {
            let s = w.sessions.get(&cn)?;
            Some(s.inv.slots(inv).iter().map(|x| x.clone().filter(|x| !x.is_empty())).collect())
        }
        Loc::Block(dim, p) => read_block(w, dim, p).map(|v| (*v).clone()),
        Loc::MobHand(r) => Some(vec![w.ents.mobs.list.get(&r)?.equipment.clone()]),
        Loc::BeSlots(dim, p) => be_slots::read(w, dim, p),
        Loc::MobInv(r) => {
            let m = w.ents.mobs.list.get(&r)?;
            let mut v: Vec<Option<Stack>> = m.inv.clone().unwrap_or_default().into_iter().map(|x| x.filter(|x| !x.is_empty())).collect();
            v.resize(crate::game::mobs::ride::script_inventory_size(m)?, None);
            Some(v)
        }
    }
}

fn read_one(w: &W, l: Loc, slot: usize) -> Option<Stack> {
    match l {
        Loc::Player(cn, inv) => w.sessions.get(&cn)?.inv.get(inv, slot).cloned(),
        Loc::MobHand(r) if slot == 0 => w.ents.mobs.list.get(&r)?.equipment.clone().filter(|s| !s.is_empty()),
        Loc::Block(dim, p) => read_block(w, dim, p)?.get(slot).cloned().flatten(),
        _ => read_all(w, l)?.get(slot).cloned().flatten(),
    }
}

/// 1 か所を書く（クライアントへも送る）。書けたら true
fn write_one(w: &mut W, l: Loc, slot: usize, st: Option<Stack>) -> bool {
    let st = st.filter(|s| !s.is_empty());
    match l {
        Loc::Player(cn, inv) => {
            let t = &w.shared.tables;
            let Some(s) = w.sessions.get_mut(&cn) else { return false };
            if slot >= s.inv.slots(inv).len() {
                return false;
            }
            // 別の物に入れ替えた（前も後も物があり、番号が変わった）か。同じ物の入れ直しは set が番号を保つ
            let before = s.inv.get(inv, slot).map(|x| x.stack_id);
            let worn = matches!(inv, Inv::Armor | Inv::Offhand).then(|| s.worn());
            let after = s.inv.set(inv, slot, st);
            if let Some(b) = worn {
                s.equip_sounds(&b, t);
            }
            let replaced = after != 0 && before.is_some_and(|b| b != after);
            match inv {
                Inv::Main => s.pending_slots.push(slot),
                Inv::Armor => {
                    // 入れ替えたときは、いったん空を送る（クライアントが「同じ物」と見ると番号を取り直さない）
                    if replaced {
                        w.out.push(cn, crate::game::inventory::inventory_slot(window::ARMOUR, slot as u32, &None, t));
                    }
                    let p = crate::game::inventory::inventory_slot(window::ARMOUR, slot as u32, &s.inv.armor[slot], t);
                    w.out.push(cn, p);
                    s.events.push(crate::game::session::Event::Equipment);
                    s.pending_slots.push(crate::game::session::PENDING_ARMOR + slot);
                }
                Inv::Offhand => {
                    // 左手は InventoryContent(119) で送る。クライアントは左手の InventorySlot を無視する（BDS 1.26.70.3 も
                    // /replaceitem の左手を InventoryContent(119) で送る。12/17 に撮った。PocketMine-MP も同じ回避をしている）。
                    // 前は InventorySlot(119, 0) で送っていて、鯖移動の復元などでスクリプトが左手を書くたびに、サーバーだけ中身と
                    // 番号が進んだ（12/12 資源4「左手の盾が画面に出ない」・12/16 Earth「左手が外せない」）
                    if replaced {
                        w.out.push(cn, crate::game::inventory::inventory_content(window::OFFHAND, &[None], t));
                    }
                    let p = crate::game::inventory::inventory_content(window::OFFHAND, &s.inv.offhand, t);
                    w.out.push(cn, p);
                    s.events.push(crate::game::session::Event::Equipment);
                    // tick の境目にもう一度送る（12/12 資源4: 鯖移動で入れた左手の盾が画面に出なかった。サーバー側には入っていた）
                    s.pending_slots.push(crate::game::session::PENDING_OFFHAND);
                }
                Inv::Ui => {
                    let p = crate::game::inventory::inventory_slot(window::UI, slot as u32, &s.inv.ui[slot], t);
                    w.out.push(cn, p);
                }
                // 開いているエンダーチェストの窓
                Inv::Opened if s.inv.ender_open => {
                    if let Some(r) = s.container {
                        let now = s.inv.opened.as_ref().and_then(|o| o.get(slot).cloned()).flatten();
                        w.out.push(cn, crate::game::inventory::inventory_slot(r.window as u32, slot as u32, &now, t));
                    }
                    if let Some(v) = s.inv.opened.clone() {
                        s.inv.ender = v.into_iter().map(|x| x.filter(|x| !x.is_empty())).collect();
                        s.inv.ender.resize(27, None);
                    }
                }
                _ => {}
            }
            true
        }
        Loc::BeSlots(dim, p) => be_slots::write(w, dim, p, slot, st),
        Loc::Block(dim, p) => {
            let _d = crate::game::dim::enter(dim);
            crate::game::blocks::hopper::replace_slot(w.sessions, w.shared, w.out, p, slot as i32, st, false).is_ok()
        }
        Loc::MobHand(r) => {
            if slot != 0 {
                return false;
            }
            let Some(m) = w.ents.mobs.list.get_mut(&r) else { return false };
            m.equipment = st;
            true
        }
        Loc::MobInv(r) => {
            let Some(m) = w.ents.mobs.list.get_mut(&r) else { return false };
            let Some(n) = crate::game::mobs::ride::script_inventory_size(m) else { return false };
            if slot >= n {
                return false;
            }
            let inv = m.inv.get_or_insert_with(Vec::new);
            inv.resize(inv.len().max(n), None);
            inv[slot] = st;
            m.persistent = true;
            true
        }
    }
}

fn to_js<'js>(c: &Ctx<'js>, j: Option<String>) -> Result<Value<'js>> {
    match j {
        Some(j) => c.json_parse(j),
        None => Ok(Value::new_null(c.clone())),
    }
}

// ---- 鯖移動で運ぶ隠しの欄 karo:carry（KARO_ITEM_CARRY=on のときだけ） ----
//
// アドオン（MakeCountry の portable-item-codec.ts）は持ち物を typeId・数・名前・説明文・エンチャント・耐久・動的プロパティ・ポーション・
// ロック・死んでも残る・置ける/壊せる・壊れない・染めの色（と、品の inventory 部品があれば中身）で Core に保存する。
// aux（効能付きの矢・ヤギの角笛・怪しいシチューなど）と、そのほかの NBT（旗の模様・花火・壺・本・地図の番号など）は落ちる。
// on のときは、それを持つ物にだけ動的プロパティ karo:carry を見せる（20-inventory.js）。アドオンはそれを dyp として保存し、
// 行き先で setDynamicProperty で戻すので、そこで元の aux と NBT に戻す。
// - 地図は絵を入れず札（出どころ・送り元の口と番号・形）だけ。行き先の karo が送り元の口から絵を取る（game/maps.rs の carry_in）。
// - アドオンの上限（1 品 12 万字・全体 40 万字・超えると移動を断る）に触れないよう、1 つ CARRY_MAX_ONE 字・同じ tick に
//   CARRY_MAX_TICK 字まで。超える物には付けない（今まで通り落ちる）。
// 行き先が BDS だと、重ねられる物で setDynamicProperty が投げ、アドオンの預かりに回る（今と違う）ので、既定は off。

/// KARO_ITEM_CARRY=on
pub(crate) fn carry_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_ITEM_CARRY").is_ok_and(|v| matches!(v.trim(), "on" | "1" | "true")))
}

/// karo:carry 1 つの上限（字）
const CARRY_MAX_ONE: usize = 4096;
/// 同じ tick に出す karo:carry の合計の上限（字。アドオンは持ち物を 1 tick で読む。全体 40 万字の上限に余りを残す）
const CARRY_MAX_TICK: usize = 24576;
static CARRY_TICK: std::sync::Mutex<(u64, usize)> = std::sync::Mutex::new((u64::MAX, 0));

/// アドオンが自分で保存する NBT の鍵（これだけの物には karo:carry を付けない。20-inventory.js の _carryNeed と同じ）
/// 色（customColor）は入れない: 革の防具・花火の星などは染めの部品（Dyeable）を見せない（BDS 1.26.70.3 と同じ。見せるのは狼の鎧だけ）ので、
/// アドオンの dyeColor は空になり、色は karo:carry でしか運べない（12/13 carry-real の試験: 入れていた 17bfc20 で革の色が落ちた）
/// karo_dp_bds_old（item_dp.rs。合わせたときに隠れた元の BDS の値）は運ばない（戻すときにこの鯖の記録から使う）
const CARRY_ADDON_KEYS: &[&str] = &["ench", "Damage", "karo_dp", crate::game::item_dp::SHADOW_KEY, "minecraft:item_lock", "minecraft:keep_on_death", "CanPlaceOn", "CanDestroy", "Unbreakable"];

/// 中身の入れ物の鍵（シュルカーボックスの Items・バンドルの中身と重さ）
const CARRY_CONTENT_KEYS: [&str; 3] = ["Items", crate::game::bundle::CONTENT, crate::game::bundle::WEIGHT];

/// own_contents（スクリプトに中身＝ItemInventoryComponent を見せる物。シュルカーボックス・バンドル）なら中身を抜く。
/// アドオンは中身を 1 つずつ自分で保存して戻す（MakeCountry の portable-item-codec の storage）ので、運ぶと同じものを 2 回持つ
/// （12/13 carry-real: 地図入りのシュルカーで 1 品 12 万字を超え、移動そのものが止まった）
fn carry_strip(s: &Stack, own_contents: bool) -> std::borrow::Cow<'_, Stack> {
    if !own_contents || !s.nbt.as_ref().is_some_and(|n| n.0.iter().any(|(k, _)| CARRY_CONTENT_KEYS.contains(&k.as_str()))) {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut x = s.clone();
    if let Some(n) = &mut x.nbt {
        n.0.retain(|(k, _)| !CARRY_CONTENT_KEYS.contains(&k.as_str()));
        if n.0.is_empty() {
            x.nbt = None;
        }
    }
    std::borrow::Cow::Owned(x)
}

/// karo:carry が要るか（上限は見ない。getDynamicPropertyIds 用で、tick の上限を使わない）
pub(crate) fn carry_need(s: &Stack, own_contents: bool) -> bool {
    !carry_plain(&carry_strip(s, own_contents))
}

fn carry_plain(s: &Stack) -> bool {
    s.meta == 0
        && s.nbt.as_ref().is_none_or(|n| {
            n.0.iter().all(|(k, v)| match k.as_str() {
                "display" => matches!(v, Nbt::Compound(d) if d.0.iter().all(|(k, _)| k == "Name" || k == "Lore")),
                k => CARRY_ADDON_KEYS.contains(&k),
            })
        })
}

fn walk_map_ids(v: &Nbt, out: &mut Vec<i64>) {
    match v {
        Nbt::Compound(c) => {
            for (k, x) in &c.0 {
                if k == "map_uuid" {
                    if let Some(id) = c.int("map_uuid") {
                        if !out.contains(&id) {
                            out.push(id);
                        }
                    }
                } else {
                    walk_map_ids(x, out);
                }
            }
        }
        Nbt::List(_, l) => l.iter().for_each(|x| walk_map_ids(x, out)),
        _ => {}
    }
}

fn remap_map_ids(v: &mut Nbt, map: &HashMap<i64, i64>) {
    match v {
        Nbt::Compound(c) => {
            for (k, x) in c.0.iter_mut() {
                if k == "map_uuid" {
                    let old = match x {
                        Nbt::Long(v) => Some(*v),
                        Nbt::Int(v) => Some(*v as i64),
                        _ => None,
                    };
                    if let Some(n) = old.and_then(|o| map.get(&o)) {
                        *x = Nbt::Long(*n);
                    }
                } else {
                    remap_map_ids(x, map);
                }
            }
        }
        Nbt::List(_, l) => l.iter_mut().for_each(|x| remap_map_ids(x, map)),
        _ => {}
    }
}

/// 物 → karo:carry の文字（"k2:" + zlib + base64 の NBT {Name, Damage(aux), tag, maps: [札]}）。要らない物・上限を越える物は None
pub(crate) fn carry_out(shared: &crate::game::session::Shared, tick: u64, s: &Stack, own_contents: bool) -> Option<String> {
    use base64::Engine;
    let stripped = carry_strip(s, own_contents);
    let s: &Stack = &stripped;
    if carry_plain(s) {
        return None;
    }
    let mut c = Compound::new().with("Name", Nbt::String(shared.tables.name(s.id).to_string())).with("Damage", Nbt::Int(s.meta as i32));
    if let Some(n) = &s.nbt {
        let mut tag = n.clone();
        tag.0.retain(|(k, _)| k != "karo_dp" && k != crate::game::item_dp::SHADOW_KEY);
        let mut ids = vec![];
        walk_map_ids(&Nbt::Compound(tag.clone()), &mut ids);
        let maps: Vec<Nbt> = ids
            .into_iter()
            .filter_map(|id| {
                let r = crate::game::maps::carry_out(shared, id)?;
                let mut m = Compound::new()
                    .with("id", Nbt::Long(id))
                    .with("origin", Nbt::String(r.origin))
                    .with("dim", Nbt::Int(r.dim))
                    .with("scale", Nbt::Byte(r.scale as i8))
                    .with("cx", Nbt::Int(r.cx))
                    .with("cz", Nbt::Int(r.cz))
                    .with("locked", Nbt::Byte(r.locked as i8));
                if let Some(u) = r.src_url {
                    m.insert("url", Nbt::String(u));
                }
                Some(Nbt::Compound(m))
            })
            .collect();
        if !maps.is_empty() {
            c.insert("maps", Nbt::List(10, maps));
        }
        c.insert("tag", Nbt::Compound(tag));
    }
    let raw = crate::proto::nbt::to_bytes(Enc::LittleEndian, &c);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::Write::write_all(&mut z, &raw).ok()?;
    let out = format!("k2:{}", base64::engine::general_purpose::STANDARD.encode(z.finish().ok()?));
    if out.len() > CARRY_MAX_ONE {
        return None;
    }
    let mut b = CARRY_TICK.lock().unwrap();
    if b.0 != tick {
        *b = (tick, 0);
    }
    if b.1 + out.len() > CARRY_MAX_TICK {
        return None;
    }
    b.1 += out.len();
    Some(out)
}

/// karo:carry を物 cur に戻す。種類が違えば何もしない（None）。数はそのまま、アドオンが自分で戻した欄（CARRY_ADDON_KEYS と
/// 名前・説明文）は cur のものを使い、ほか（aux と NBT）は運んできたものにする
pub(crate) fn carry_in(shared: &crate::game::session::Shared, cur: &Stack, text: &str) -> Option<Stack> {
    use base64::Engine;
    // k1: 前の形（地図の絵ごと。12/13 14:31〜 本番の ba610d5 が Core に残したもの）も受ける
    let (k1, body) = match text.strip_prefix("k2:") {
        Some(b) => (false, b),
        None => (true, text.strip_prefix("k1:")?),
    };
    let b = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
    let mut raw = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(flate2::read::ZlibDecoder::new(&b[..]), if k1 { 16 << 20 } else { 1 << 20 }), &mut raw).ok()?;
    let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&raw), Enc::LittleEndian).ok()?;
    let name = c.str("Name")?;
    if name != shared.tables.name(cur.id) {
        return None;
    }
    let meta = c.int("Damage").unwrap_or(0) as u32;
    let mut tag = c.compound("tag").cloned().unwrap_or_default();
    // 地図: この鯖の番号にする（絵は送り元の口から後で取る）
    let mut remap = HashMap::new();
    if let Some(Nbt::List(_, l)) = c.get("maps") {
        for m in l {
            let Nbt::Compound(m) = m else { continue };
            let (Some(id), Some(origin)) = (m.int("id"), m.str("origin")) else { continue };
            if k1 {
                if let Some(n) = m.compound("data").and_then(|d| crate::game::maps::carry_in_data(shared, origin, d)) {
                    remap.insert(id, n);
                }
                continue;
            }
            let r = crate::game::maps::CarryRef {
                origin: origin.to_string(),
                src_id: id,
                src_url: m.str("url").map(|s| s.to_string()),
                dim: m.int("dim").unwrap_or(0) as i32,
                scale: m.int("scale").unwrap_or(0).clamp(0, 4) as u8,
                cx: m.int("cx").unwrap_or(0) as i32,
                cz: m.int("cz").unwrap_or(0) as i32,
                locked: m.int("locked").unwrap_or(0) != 0,
            };
            if let Some(n) = crate::game::maps::carry_in(shared, &r) {
                remap.insert(id, n);
            }
        }
    }
    if !remap.is_empty() {
        let mut v = Nbt::Compound(tag);
        remap_map_ids(&mut v, &remap);
        let Nbt::Compound(t) = v else { unreachable!() };
        tag = t;
    }
    // アドオンが戻した欄は cur から
    let curn = cur.nbt.clone().unwrap_or_default();
    tag.0.retain(|(k, _)| !CARRY_ADDON_KEYS.contains(&k.as_str()));
    let mut display = match tag.get("display") {
        Some(Nbt::Compound(d)) => d.clone(),
        _ => Compound::new(),
    };
    display.0.retain(|(k, _)| k != "Name" && k != "Lore");
    if let Some(Nbt::Compound(d)) = curn.get("display") {
        for (k, v) in &d.0 {
            if k == "Name" || k == "Lore" {
                display.insert(k, v.clone());
            }
        }
    }
    tag.0.retain(|(k, _)| k != "display");
    if !display.0.is_empty() {
        tag.insert("display", Nbt::Compound(display));
    }
    for (k, v) in &curn.0 {
        if CARRY_ADDON_KEYS.contains(&k.as_str()) {
            tag.insert(k, v.clone());
        }
    }
    // 中身を運ばなかった入れ物（carry_strip）: 中身は cur のまま（アドオンが自分で戻す）
    if !tag.0.iter().any(|(k, _)| CARRY_CONTENT_KEYS.contains(&k.as_str())) {
        for (k, v) in &curn.0 {
            if CARRY_CONTENT_KEYS.contains(&k.as_str()) {
                tag.insert(k, v.clone());
            }
        }
    }
    let block_rid = shared.tables.item_block(name, meta);
    Some(Stack { id: cur.id, meta, count: cur.count, block_rid, nbt: (!tag.0.is_empty()).then_some(tag), stack_id: 0 })
}

pub(super) fn register<'js>(ctx: &Ctx<'js>, o: &Object<'js>, p: &Pk) -> Result<()> {
    #[allow(unused_variables)]
    let (pi, uuid, pack_name) = (p.pi, p.uuid.clone(), p.name.clone());
    o.set("carry_on", carry_enabled())?;
    o.set(
        "carry_out",
        Function::new(ctx.clone(), |json: String, own_contents: rquickjs::function::Opt<bool>| -> Option<String> {
            let j = serde_json::from_str::<serde_json::Value>(&json).ok()?;
            with_w(|w| carry_out(w.shared, w.tick, &item_from_json(w, &j)?, own_contents.0.unwrap_or(false))).flatten()
        })?,
    )?;
    o.set(
        "carry_need",
        Function::new(ctx.clone(), |json: String, own_contents: bool| -> bool {
            let Ok(j) = serde_json::from_str::<serde_json::Value>(&json) else { return false };
            with_w(|w| Some(carry_need(&item_from_json(w, &j)?, own_contents))).flatten().unwrap_or(false)
        })?,
    )?;
    o.set(
        "carry_in",
        Function::new(ctx.clone(), |json: String, text: String| -> Option<String> {
            let j = serde_json::from_str::<serde_json::Value>(&json).ok()?;
            with_w(|w| Some(item_json(w, &carry_in(w.shared, &item_from_json(w, &j)?, &text)?).to_string())).flatten()
        })?,
    )?;
    // プレイヤーの持ち物（前からの名前。c_get(0, …) と同じ）
    o.set(
        "inv_get",
        Function::new(ctx.clone(), |c: Ctx<'js>, id: String, slot: f64| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let l = loc(w, 0, &id)?;
                Some(item_json_str(w, &read_one(w, l, slot as usize)?))
            })
            .flatten();
            to_js(&c, j)
        })?,
    )?;
    o.set(
        "inv_set",
        Function::new(ctx.clone(), |id: String, slot: f64, json: Option<String>| {
            with_w(|w| {
                let Some(l) = loc(w, 0, &id) else { return };
                let st = json.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()).and_then(|j| item_from_json(w, &j));
                write_one(w, l, slot as usize, st);
            });
        })?,
    )?;
    // 独自エンティティの minecraft:inventory の設定（[大きさ, container_type, 吸い出せる, private, restrict_to_owner, 強さごとの追加]。無ければ null）
    o.set(
        "ent_inv_meta",
        Function::new(ctx.clone(), |c: Ctx<'js>, owner: String| -> Result<Value<'js>> {
            let j = with_w(|w| match target(w, &owner)? {
                Ent::Mob(r) => {
                    let (n, t, s, p, ro, a) = crate::game::mobs::ride::script_inventory_meta(w.ents.mobs.list.get(&r)?)?;
                    Some(serde_json::json!([n, t, s, p, ro, a]).to_string())
                }
                _ => None,
            })
            .flatten();
            to_js(&c, j)
        })?,
    )?;
    // 入れ物の大きさ（無ければ -1）
    o.set(
        "c_size",
        Function::new(ctx.clone(), |kind: f64, owner: String| -> f64 {
            with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                Some(match l {
                    Loc::Player(cn, inv) => w.sessions.get(&cn)?.inv.slots(inv).len(),
                    Loc::MobHand(_) => 1,
                    Loc::Block(dim, p) => read_block(w, dim, p)?.len(),
                    Loc::MobInv(_) | Loc::BeSlots(..) => read_all(w, l)?.len(),
                } as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    o.set(
        "c_get",
        Function::new(ctx.clone(), |c: Ctx<'js>, kind: f64, owner: String, slot: f64| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                Some(item_json(w, &read_one(w, l, slot as usize)?).to_string())
            })
            .flatten();
            to_js(&c, j)
        })?,
    )?;
    // 全部（[中身 or null, ...]。入れ物が無ければ null）
    o.set(
        "c_list",
        Function::new(ctx.clone(), |c: Ctx<'js>, kind: f64, owner: String| -> Result<Value<'js>> {
            let j = with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                let v: Vec<serde_json::Value> = read_view(w, l)?.iter().map(|s| s.as_ref().map(|s| item_json(w, s)).unwrap_or(serde_json::Value::Null)).collect();
                Some(serde_json::Value::Array(v).to_string())
            })
            .flatten();
            to_js(&c, j)
        })?,
    )?;
    // 空きの数（作らずに数える）
    o.set(
        "c_empty",
        Function::new(ctx.clone(), |kind: f64, owner: String| -> f64 {
            with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                Some(match l {
                    Loc::Player(cn, inv) => w.sessions.get(&cn)?.inv.slots(inv).iter().filter(|x| x.as_ref().is_none_or(|s| s.is_empty())).count(),
                    _ => read_view(w, l)?.iter().filter(|x| x.is_none()).count(),
                } as f64)
            })
            .flatten()
            .unwrap_or(0.0)
        })?,
    )?;
    o.set(
        "c_set",
        Function::new(ctx.clone(), |kind: f64, owner: String, slot: f64, json: Option<String>| -> bool {
            with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                let st = json.and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()).and_then(|j| item_from_json(w, &j));
                Some(write_one(w, l, slot as usize, st))
            })
            .flatten()
            .unwrap_or(false)
        })?,
    )?;
    // 入れる（前から順に、空きか同じ物の重ねられる所へ）。入らなかった数を返す（入れ物が無ければ -1）
    o.set(
        "c_add",
        Function::new(ctx.clone(), |kind: f64, owner: String, json: String| -> f64 {
            with_w(|w| {
                let l = loc(w, kind as i32, &owner)?;
                let j = serde_json::from_str::<serde_json::Value>(&json).ok()?;
                let st = item_from_json(w, &j)?;
                if let Loc::Player(cn, Inv::Main) = l {
                    let t = &w.shared.tables;
                    let s = w.sessions.get_mut(&cn)?;
                    let (left, touched) = s.inv.add_first_fit(st, t);
                    s.pending_slots.extend(touched);
                    return Some(left.map(|x| x.count as f64).unwrap_or(0.0));
                }
                // ビーコン・模様入りの本棚は、BDS 1.26.70.3 の addItem が何でも「全部入った」と返す（中身は変わらない）
                if let Loc::BeSlots(dim, p) = l {
                    if be_slots::add_swallows(w, dim, p) {
                        return Some(0.0);
                    }
                }
                let mut items = read_all(w, l)?;
                let max = w.shared.tables.max_count(st.id).max(1);
                let mut left = st.count;
                let mut writes = vec![];
                // BDS と同じく前から 1 回だけ（空きか重ねられる所の最初へ）
                {
                    for (i, it) in items.iter_mut().enumerate() {
                        if left == 0 {
                            break;
                        }
                        match it {
                            Some(e) if e.same_kind(&st) && e.count < max => {
                                let n = (max - e.count).min(left);
                                e.count += n;
                                left -= n;
                                writes.push(i);
                            }
                            None => {
                                let mut x = st.clone();
                                x.count = left.min(max);
                                left -= x.count;
                                *it = Some(x);
                                writes.push(i);
                            }
                            _ => {}
                        }
                    }
                }
                for i in writes {
                    write_one(w, l, i, items[i].clone());
                }
                Some(left as f64)
            })
            .flatten()
            .unwrap_or(-1.0)
        })?,
    )?;
    o.set("item_lks", Function::new(ctx.clone(), || -> &'static str { include_str!("../../../data/vanilla/1.26.66/item_lockeys.json") })?)?;
    // アドオンの物の localizationKey（BDS 1.26.70.3 で 10129 種を測った）: display_name があればその文字、
    // ブロックのアイテムは tile.<名>.name、スポーンエッグは item.spawn_egg.entity.<モブ>.name、ほかは item.<名>（.name は付かない）
    o.set(
        "item_lk_addon",
        Function::new(ctx.clone(), |name: String| -> String { crate::game::addon_items::addon_lk(&name, crate::script::shared().is_some_and(|sh| sh.blocks.default_of(&name).is_some())) })?,
    )?;
    // パックが新しい形式で定義し直したバニラの物か（items.rs の Tables.replaced）。そうならバニラの表を使わずアドオンの物と同じに扱う
    o.set(
        "item_replaced",
        Function::new(ctx.clone(), |name: String| -> bool {
            crate::script::shared().is_some_and(|sh| sh.tables.by_name(&name).is_some_and(|i| sh.tables.replaced.contains(&i.id)))
        })?,
    )?;
    o.set("item_legacy_over", Function::new(ctx.clone(), |name: String| -> bool { crate::game::addon_items::legacy_override(&name) })?)?;
    // BDS で測ったバニラの物の性質（1 件の JSON。表に無ければ空の文字）と、ポーションの効果の長さ
    o.set("item_bds", Function::new(ctx.clone(), |name: String| -> String { crate::game::bds_items::row_json(&name).unwrap_or_default() })?)?;
    o.set("potions_bds", Function::new(ctx.clone(), || -> String { crate::game::bds_items::potions_json() })?)?;
    // アイテムの性質 [最大数, 最大耐久(0 = なし), 防具の場所, 食べ物 [満腹, 隠し満腹度の係数, いつでも, 残る物] | null, 道具の種類, エンチャントの種類のビット, 防御, 左手に持てる(アドオン)]
    o.set(
        "item_info",
        Function::new(ctx.clone(), |c: Ctx<'js>, name: String| -> Result<Value<'js>> {
            let Some(sh) = crate::script::shared() else { return Ok(Value::new_null(c.clone())) };
            let t = &sh.tables;
            let Some(i) = t.by_name(&name) else { return Ok(Value::new_null(c.clone())) };
            let food = sh.body.foods.by_id.get(&i.id).map(|f| {
                let m = f.modifier;
                serde_json::json!([f.nutrition, m, f.can_always_eat, f.converts_to.map(|x| t.name(x).to_string())])
            });
            let j = serde_json::json!([
                i.max_count,
                i.durability.max(0),
                i.armour.clone(),
                food,
                i.tool.as_ref().map(|x| x.0.clone()),
                crate::game::enchant::category(t, i.id),
                i.defence,
                crate::game::bp::item::get(&name).is_some_and(|x| x.off_hand),
                // アドオンの物: minecraft:enchantable を書いたか（BDS は書いた物だけ部品を出す。耐久や防具だけでは出ない）
                crate::game::bp::item::get(&name).is_some_and(|x| x.enchant.is_some()),
                // アドオンの物の minecraft:cooldown（組の名前は名前空間が無ければ minecraft: を付ける・tick は切り捨て。BDS 1.26.70.3）
                crate::game::bp::item::get(&name).and_then(|x| x.cooldown.as_ref()).map(|(c, t)| serde_json::json!([if c.contains(':') { c.clone() } else { format!("minecraft:{c}") }, t]))
            ]);
            c.json_parse(j.to_string())
        })?,
    )?;
    // ItemTypes.getAll（名前の一覧）
    o.set(
        "item_all",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let v: Vec<String> = crate::script::shared().map(|sh| sh.tables.items.iter().filter(|i| i.id != 0).map(|i| i.name.clone()).collect()).unwrap_or_default();
            v.into_js(&c)
        })?,
    )?;
    // エンチャントの表 [[番号, 名前, 最大, 付けられる道具のビット, 両立しない組], ...]
    o.set(
        "ench_defs",
        Function::new(ctx.clone(), |c: Ctx<'js>| -> Result<Value<'js>> {
            let v: Vec<serde_json::Value> = crate::game::enchant::DEFS.iter().map(|d| serde_json::json!([d.id, d.name, d.max, d.items, d.group])).collect();
            c.json_parse(serde_json::Value::Array(v).to_string())
        })?,
    )?;
    Ok(())
}

/// ビーコン・書見台・模様入りの本棚・ジュークボックスの inventory（BDS 1.26.70.3 で測った。tools/use-cmp/blockmisc）。
/// ホッパーや窓の仕組み（blocks/hopper.rs）には入れず、スクリプトからだけ読み書きする。
/// - ビーコン: 1 マス・いつも空（setItem は何もしない）
/// - 書見台: 1 マス・本と本と羽ペン・記入済みの本だけ（book と hasBook）
/// - 模様入りの本棚: 6 マス・本の類だけ（Items。BDS は books_stored の状態を変えない）
/// - ジュークボックス: 1 マス・レコードだけ（RecordItem）
mod be_slots {
    use super::*;
    use crate::proto::nbt::{Compound, Value as Nbt};

    fn name_at(w: &W, p: [i32; 3]) -> Option<String> {
        let rid = super::super::block::rid_at(w, crate::game::dim::current(), p)?;
        w.shared.blocks.by_hash(rid).map(|b| b.name.clone())
    }

    pub fn add_swallows(w: &W, dim: i32, p: [i32; 3]) -> bool {
        let _d = crate::game::dim::enter(dim);
        matches!(name_at(w, p).as_deref(), Some("minecraft:beacon" | "minecraft:chiseled_bookshelf"))
    }

    fn stack_of(w: &W, c: Option<&Compound>) -> Option<Stack> {
        c.and_then(|c| crate::game::inventory::stack_from_nbt(c, &w.shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty())
    }

    pub fn read(w: &W, dim: i32, p: [i32; 3]) -> Option<Vec<Option<Stack>>> {
        let _d = crate::game::dim::enter(dim);
        let sh = w.shared;
        let be = sh.world()?.block_entity(p, &sh.blocks, sh.fallback_block).unwrap_or_default();
        Some(match name_at(w, p)?.as_str() {
            "minecraft:beacon" => vec![None],
            "minecraft:lectern" => vec![stack_of(w, be.compound("book"))],
            "minecraft:jukebox" => vec![stack_of(w, be.compound("RecordItem"))],
            "minecraft:chiseled_bookshelf" => {
                let mut v: Vec<Option<Stack>> = match be.get("Items") {
                    Some(Nbt::List(_, l)) => l.iter().map(|x| if let Nbt::Compound(c) = x { stack_of(w, Some(c)) } else { None }).collect(),
                    _ => vec![],
                };
                v.resize(6, None);
                v
            }
            _ => return None,
        })
    }

    fn nbt_of(w: &W, st: &Stack) -> Compound {
        let mut one = st.clone();
        one.count = 1;
        let mut n = crate::game::inventory::stack_to_nbt(&one, 0, &w.shared.tables, &w.shared.blocks);
        n.0.retain(|(k, _)| k != "Slot");
        n
    }

    pub fn write(w: &mut W, dim: i32, p: [i32; 3], slot: usize, st: Option<Stack>) -> bool {
        let _d = crate::game::dim::enter(dim);
        let sh = w.shared;
        let Some(name) = name_at(w, p) else { return false };
        let Some(world) = sh.world() else { return false };
        let mut be = world.block_entity(p, &sh.blocks, sh.fallback_block).unwrap_or_default();
        let item_name = st.as_ref().map(|s| sh.tables.name(s.id).to_string());
        match name.as_str() {
            "minecraft:lectern" if slot == 0 => {
                be.insert("id", Nbt::String("Lectern".into()));
                match &st {
                    Some(s) if crate::game::blocks::lectern::is_book(item_name.as_deref().unwrap_or("")) => {
                        be.insert("hasBook", Nbt::Byte(1));
                        be.insert("book", Nbt::Compound(nbt_of(w, s)));
                        be.insert("page", Nbt::Int(0));
                        be.insert("totalPages", Nbt::Int(crate::game::blocks::lectern::pages_of(s)));
                    }
                    Some(_) => return false,
                    None => {
                        be.0.retain(|(k, _)| k != "book" && k != "totalPages");
                        be.insert("hasBook", Nbt::Byte(0));
                        be.insert("page", Nbt::Int(0));
                    }
                }
            }
            "minecraft:jukebox" if slot == 0 => {
                be.insert("id", Nbt::String("Jukebox".into()));
                match &st {
                    Some(s) if crate::game::blocks::jukebox::is_disc(item_name.as_deref().unwrap_or("")) => {
                        be.insert("RecordItem", Nbt::Compound(crate::game::inventory::stack_to_nbt(s, 0, &sh.tables, &sh.blocks)));
                    }
                    Some(_) => return false,
                    None => be.0.retain(|(k, _)| k != "RecordItem"),
                }
            }
            "minecraft:chiseled_bookshelf" if slot < 6 => {
                if st.is_some() && !matches!(item_name.as_deref(), Some("minecraft:book" | "minecraft:writable_book" | "minecraft:written_book" | "minecraft:enchanted_book" | "minecraft:knowledge_book")) {
                    return false;
                }
                let Some(mut items) = read(w, dim, p) else { return false };
                items[slot] = st;
                be.insert("id", Nbt::String("ChiseledBookshelf".into()));
                be.0.retain(|(k, _)| k != "Items");
                let empty = || {
                    let mut c = Compound::new();
                    c.insert("Count", Nbt::Byte(0));
                    c.insert("Damage", Nbt::Short(0));
                    c.insert("Name", Nbt::String(String::new()));
                    c.insert("WasPickedUp", Nbt::Byte(0));
                    c
                };
                let l = items.iter().map(|s| Nbt::Compound(s.as_ref().map(|s| nbt_of(w, s)).unwrap_or_else(empty))).collect();
                be.insert("BlockEntityVersion", Nbt::Int(0));
                be.insert("Items", Nbt::List(10, l));
            }
            _ => return false,
        }
        world.set_block_entity(p, Some(be.clone()), &sh.blocks, sh.fallback_block);
        let mut b = be;
        b.insert("x", Nbt::Int(p[0]));
        b.insert("y", Nbt::Int(p[1]));
        b.insert("z", Nbt::Int(p[2]));
        let pkt = crate::game::blocks::block_actor_data(p, &b);
        w.out.broadcast(w.sessions, &pkt, None);
        true
    }
}

#[cfg(test)]
mod item_dp_tests {
    use super::*;
    use crate::proto::nbt::{Compound, Value as Nbt};

    /// stack_from_nbt を通らずに来た BDS の形の品も、スクリプトには dp として見せる（item_dp.rs）
    #[test]
    fn script_sees_bds_dynamic_properties() {
        static T: std::sync::OnceLock<crate::game::items::Tables> = std::sync::OnceLock::new();
        let t = T.get_or_init(|| crate::game::items::Tables::load(&crate::data::vanilla_items()));
        let dp = Compound::new().with("362df8ab-0aa0-43ff-b4b7-2469abecb558", Nbt::Compound(Compound::new().with("bp:data:len", Nbt::Double(1.0)).with("bp:data_0", Nbt::String("[]".into()))));
        let s = Stack { id: t.by_name("minecraft:diamond_sword").unwrap().id, meta: 0, count: 1, block_rid: 0, nbt: Some(Compound::new().with(crate::game::item_dp::BDS_KEY, Nbt::Compound(dp))), stack_id: 0 };
        let j = item_json_t(t, &s);
        assert_eq!(j["dp"], serde_json::json!({"bp:data:len": 1.0, "bp:data_0": "[]"}));
        // 書き戻すと karo_dp だけになる（DynamicProperties は残らない）
        let back = item_from_json_t(t, &j).unwrap();
        let n = back.nbt.unwrap();
        assert!(n.get(crate::game::item_dp::BDS_KEY).is_none());
        assert!(n.str("karo_dp").is_some());
    }
}
