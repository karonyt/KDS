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

/// 入れ物の中身を全部（写し）。入れ物が無ければ None
fn read_all(w: &W, l: Loc) -> Option<Vec<Option<Stack>>> {
    match l {
        Loc::Player(cn, inv) => {
            let s = w.sessions.get(&cn)?;
            Some(s.inv.slots(inv).iter().map(|x| x.clone().filter(|x| !x.is_empty())).collect())
        }
        Loc::Block(dim, p) => {
            let _d = crate::game::dim::enter(dim);
            let c = crate::game::blocks::place::Ctx::new(w.shared)?;
            let mut acc = crate::game::blocks::hopper::Acc::new(&c);
            let mut bw = w.shared.bw().lock().unwrap();
            let cont = acc.open(&mut bw, p)?;
            let items = cont.items.clone();
            acc.close(&mut bw, &mut HashMap::new(), &mut crate::game::players::Outbox::new(), cont);
            Some(items)
        }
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
            s.inv.set(inv, slot, st);
            match inv {
                Inv::Main => s.pending_slots.push(slot),
                Inv::Armor => {
                    let p = crate::game::inventory::inventory_slot(window::ARMOUR, slot as u32, &s.inv.armor[slot], t);
                    w.out.push(cn, p);
                    s.events.push(crate::game::session::Event::Equipment);
                    s.pending_slots.push(crate::game::session::PENDING_ARMOR + slot);
                }
                Inv::Offhand => {
                    let p = crate::game::inventory::inventory_slot(window::OFFHAND, 0, &s.inv.offhand[0], t);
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
// アドオン（MakeCountry の transfer.ts）は持ち物を typeId・数・名前・説明文・エンチャント・耐久・動的プロパティ・ポーションだけで
// Core に保存する。aux（効能付きの矢・ヤギの角笛など）と、そのほかの NBT（染めた革・旗の模様・花火・壺・地図の番号など）は落ちる。
// on のときは、表せない中身のある物にだけ動的プロパティ karo:carry を見せる（20-inventory.js）。アドオンはそれを dyp として保存し、
// 行き先で setDynamicProperty で戻すので、そこで元の aux と NBT に戻す。中の地図は中身ごと運び、行き先の番号に付け替える（maps::carry_in）。
// 行き先が BDS だと、重ねられる物で setDynamicProperty が投げ、アドオンの預かりに回る（今と違う）ので、既定は off。

/// KARO_ITEM_CARRY=on
pub(crate) fn carry_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_ITEM_CARRY").is_ok_and(|v| matches!(v.trim(), "on" | "1" | "true")))
}

/// アドオンが自分で保存する NBT の鍵（これだけの物には karo:carry を付けない）
fn carry_plain(s: &Stack) -> bool {
    s.meta == 0
        && s.nbt.as_ref().is_none_or(|n| {
            n.0.iter().all(|(k, v)| match k.as_str() {
                "ench" | "Damage" | "karo_dp" => true,
                "display" => matches!(v, Nbt::Compound(d) if d.0.iter().all(|(k, _)| k == "Name" || k == "Lore")),
                _ => false,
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

/// 物 → karo:carry の文字（"k1:" + zlib + base64 の NBT {Name, Damage(aux), tag, maps: [{origin, data}]}）。要らない物は None
pub(crate) fn carry_out(shared: &crate::game::session::Shared, s: &Stack) -> Option<String> {
    use base64::Engine;
    if carry_plain(s) {
        return None;
    }
    let mut c = Compound::new().with("Name", Nbt::String(shared.tables.name(s.id).to_string())).with("Damage", Nbt::Int(s.meta as i32));
    if let Some(n) = &s.nbt {
        let mut tag = n.clone();
        tag.0.retain(|(k, _)| k != "karo_dp");
        let mut ids = vec![];
        walk_map_ids(&Nbt::Compound(tag.clone()), &mut ids);
        let maps: Vec<Nbt> = ids
            .into_iter()
            .filter_map(|id| crate::game::maps::carry_out(shared, id).map(|(o, d)| Nbt::Compound(Compound::new().with("id", Nbt::Long(id)).with("origin", Nbt::String(o)).with("data", Nbt::Compound(d)))))
            .collect();
        if !maps.is_empty() {
            c.insert("maps", Nbt::List(10, maps));
        }
        c.insert("tag", Nbt::Compound(tag));
    }
    let raw = crate::proto::nbt::to_bytes(Enc::LittleEndian, &c);
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut z, &raw).ok()?;
    Some(format!("k1:{}", base64::engine::general_purpose::STANDARD.encode(z.finish().ok()?)))
}

/// karo:carry を物 cur に戻す。種類が違えば何もしない（None）。数はそのまま、アドオンが自分で戻した名前・説明文・エンチャント・耐久・
/// 動的プロパティは cur のものを使い、ほか（aux と NBT）は運んできたものにする
pub(crate) fn carry_in(shared: &crate::game::session::Shared, cur: &Stack, text: &str) -> Option<Stack> {
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD.decode(text.strip_prefix("k1:")?).ok()?;
    let mut raw = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(flate2::read::ZlibDecoder::new(&b[..]), 16 << 20), &mut raw).ok()?;
    let c = crate::proto::nbt::read_compound(&mut crate::proto::io::Reader::new(&raw), Enc::LittleEndian).ok()?;
    let name = c.str("Name")?;
    if name != shared.tables.name(cur.id) {
        return None;
    }
    let meta = c.int("Damage").unwrap_or(0) as u32;
    let mut tag = c.compound("tag").cloned().unwrap_or_default();
    // 地図: この鯖に入れて番号を付け替える
    let mut remap = HashMap::new();
    if let Some(Nbt::List(_, l)) = c.get("maps") {
        for m in l {
            let Nbt::Compound(m) = m else { continue };
            let (Some(id), Some(o), Some(d)) = (m.int("id"), m.str("origin"), m.compound("data")) else { continue };
            if let Some(n) = crate::game::maps::carry_in(shared, o, d) {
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
    tag.0.retain(|(k, _)| !matches!(k.as_str(), "ench" | "Damage" | "karo_dp"));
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
        if matches!(k.as_str(), "ench" | "Damage" | "karo_dp") {
            tag.insert(k, v.clone());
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
        Function::new(ctx.clone(), |json: String| -> Option<String> {
            let j = serde_json::from_str::<serde_json::Value>(&json).ok()?;
            with_w(|w| carry_out(w.shared, &item_from_json(w, &j)?)).flatten()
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
                    Loc::Block(..) | Loc::MobInv(_) | Loc::BeSlots(..) => read_all(w, l)?.len(),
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
                let v: Vec<serde_json::Value> = read_all(w, l)?.iter().map(|s| s.as_ref().map(|s| item_json(w, s)).unwrap_or(serde_json::Value::Null)).collect();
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
                    _ => read_all(w, l)?.iter().filter(|x| x.is_none()).count(),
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
