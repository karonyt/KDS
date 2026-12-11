//! バンドル（minecraft:bundle と 16 色の *_bundle）。
//!
//! 本物の BDS 1.26.66 で確かめた動き（tools/gt-join の bundle モード）:
//! - 持ち物に入ったバンドルに、サーバーが番号を付ける（tag の bundle_id: Int。ワールドで通し番号）。
//!   番号の無いバンドルには、クライアントは何も入れようとしない。
//! - 中身は 64 か所の入れ物として送る: InventoryContent 窓 125・入れ物 63（Dynamic）・dyn = bundle_id・
//!   storage item = バンドル。変わった所は InventorySlot（同じ窓・入れ物）。
//! - ItemStackRequest は入れ物 63 + dyn で場所を指す（空きか同じ物の所へ入れる）。重さは 64 まで
//!   （1 個の重さ = 64 / 重ねられる数。重ならない物は 64、バンドルは 4 + 中身）。シュルカーボックスは入らない。
//! - 保存: tag の storage_item_component_content（Slot つきの物の一覧）と bundle_weight。bundle_id は保存しない。
//!   クライアントへは bundle_id だけを送る（中身は窓 125 で送る）。
//!
//! サーバーの中では、中身はバンドルの tag の storage_item_component_content に「中の形」で持つ
//! （Name・Count・Damage・Slot・BlockHash・tag・StackId）。ブロックの表が要る保存の形への直しは
//! inventory::stack_to_nbt / stack_from_nbt でする。

use super::items::{Stack, Tables};
use crate::proto::nbt::{Compound, Value};
use std::sync::atomic::{AtomicI32, Ordering};

pub const CONTENT: &str = "storage_item_component_content";
pub const WEIGHT: &str = "bundle_weight";
pub const ID: &str = "bundle_id";
/// 中の場所の数
pub const SLOTS: usize = 64;
/// 重さの上限
pub const MAX_WEIGHT: u32 = 64;
/// バンドルの中身の窓（CONTAINER_ID_REGISTRY）と入れ物（Dynamic）
pub const WINDOW: u32 = 125;
pub const CONTAINER: u8 = 63;

/// バンドルの番号（サーバーを動かしている間の通し番号。保存はしないので、読み込むたびに付け直す）
static NEXT_ID: AtomicI32 = AtomicI32::new(1);

pub fn is_bundle(t: &Tables, id: i16) -> bool {
    if id == 0 {
        return false;
    }
    t.bundle_ids
        .get_or_init(|| t.items.iter().map(|i| i.id).filter(|&i| is_bundle_name(t.name(i)) && !t.replaced.contains(&i)).collect())
        .contains(&id)
}

fn is_bundle_name(n: &str) -> bool {
    n == "minecraft:bundle" || (n.starts_with("minecraft:") && n.ends_with("_bundle"))
}

pub fn id_of(s: &Stack) -> Option<u32> {
    s.nbt.as_ref()?.int(ID).map(|v| v as u32)
}

/// 番号が無ければ付ける。付けたら true。
pub fn ensure_id(s: &mut Stack) -> bool {
    if id_of(s).is_some() {
        return false;
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    s.nbt.get_or_insert_with(Compound::new).insert(ID, Value::Int(id));
    true
}

/// 中の形の 1 件 → 物
fn from_entry(c: &Compound, t: &Tables) -> Option<(usize, Stack)> {
    let info = t.by_name(c.str("Name")?)?;
    let s = Stack {
        id: info.id,
        meta: c.int("Damage").unwrap_or(0) as u32,
        count: c.int("Count").unwrap_or(0).clamp(0, 255) as u8,
        block_rid: c.int("BlockHash").unwrap_or(0) as u32,
        nbt: c.compound("tag").cloned(),
        stack_id: c.int("StackId").unwrap_or(0) as i32,
    };
    let slot = c.int("Slot").unwrap_or(0) as usize;
    (!s.is_empty() && slot < SLOTS).then_some((slot, s))
}

/// 物 → 中の形の 1 件
pub fn to_entry(s: &Stack, slot: usize, t: &Tables) -> Compound {
    let mut c = Compound::new();
    c.insert("Name", Value::String(t.name(s.id).to_string()));
    c.insert("Count", Value::Byte(s.count as i8));
    c.insert("Damage", Value::Short(s.meta as i16));
    c.insert("Slot", Value::Byte(slot as i8));
    if s.block_rid != 0 {
        c.insert("BlockHash", Value::Int(s.block_rid as i32));
    }
    if let Some(n) = &s.nbt {
        c.insert("tag", Value::Compound(n.clone()));
    }
    if s.stack_id != 0 {
        c.insert("StackId", Value::Int(s.stack_id));
    }
    c
}

/// 中身（64 か所）
pub fn contents(s: &Stack, t: &Tables) -> Vec<Option<Stack>> {
    let mut v = vec![None; SLOTS];
    if let Some(Value::List(_, l)) = s.nbt.as_ref().and_then(|n| n.get(CONTENT)) {
        for e in l {
            if let Value::Compound(c) = e {
                if let Some((i, st)) = from_entry(c, t) {
                    v[i] = Some(st);
                }
            }
        }
    }
    v
}

/// 中身を書き戻す（空なら項目を消す）。
pub fn set_contents(s: &mut Stack, v: &[Option<Stack>], t: &Tables) {
    let list: Vec<Value> = v
        .iter()
        .enumerate()
        .filter_map(|(i, x)| x.as_ref().filter(|x| !x.is_empty()).map(|x| Value::Compound(to_entry(x, i, t))))
        .collect();
    let n = s.nbt.get_or_insert_with(Compound::new);
    n.0.retain(|(k, _)| k != CONTENT && k != WEIGHT);
    if !list.is_empty() {
        n.insert(CONTENT, Value::List(10, list));
    }
    if n.0.is_empty() {
        s.nbt = None;
    }
}

/// 中身の重さ
pub fn content_weight(v: &[Option<Stack>], t: &Tables) -> u32 {
    v.iter().flatten().map(|s| weight(s, t)).sum()
}

/// 1 つの場所の物の重さ（数をかけたもの）
pub fn weight(s: &Stack, t: &Tables) -> u32 {
    if is_bundle(t, s.id) {
        return (4 + content_weight(&contents(s, t), t)) * s.count as u32;
    }
    let max = t.max_count(s.id).max(1) as u32;
    MAX_WEIGHT.div_ceil(max) * s.count as u32
}

/// バンドルに入れられない物
pub fn banned(s: &Stack, t: &Tables) -> bool {
    t.name(s.id).ends_with("shulker_box")
}

/// 中身を確かめる（重さ・入れられない物）。
pub fn check(v: &[Option<Stack>], t: &Tables) -> Result<(), String> {
    if let Some(b) = v.iter().flatten().find(|s| banned(s, t)) {
        return Err(format!("{} はバンドルに入らない", t.name(b.id)));
    }
    let w = content_weight(v, t);
    if w > MAX_WEIGHT {
        return Err(format!("バンドルが重すぎる（{w}/{MAX_WEIGHT}）"));
    }
    Ok(())
}

// ---- 保存の形との行き来（inventory::stack_to_nbt / stack_from_nbt から呼ぶ） ----

/// 保存する tag にする: 中身を BDS の形（Block つき）へ、bundle_weight を書き、bundle_id は外す。
pub fn tag_for_save(tag: &Compound, t: &Tables, blocks: &crate::data::Blocks) -> Compound {
    let mut out = Compound(tag.0.iter().filter(|(k, _)| k != ID && k != CONTENT && k != WEIGHT).cloned().collect());
    let tmp = Stack { id: 0, meta: 0, count: 1, block_rid: 0, nbt: Some(tag.clone()), stack_id: 0 };
    let v = contents(&tmp, t);
    if v.iter().any(|x| x.is_some()) {
        let list = v.iter().enumerate().filter_map(|(i, x)| x.as_ref().map(|s| Value::Compound(super::inventory::stack_to_nbt(s, i as u8, t, blocks)))).collect();
        out.insert(WEIGHT, Value::Int(content_weight(&v, t) as i32));
        out.insert(CONTENT, Value::List(10, list));
    }
    out
}

/// 読み込んだ tag を中の形にする（BDS の形の中身を読み直す。bundle_id は捨てて付け直させる）。
pub fn tag_from_save(tag: &mut Compound, t: &Tables) {
    tag.0.retain(|(k, _)| k != ID && k != WEIGHT);
    let Some(Value::List(_, l)) = tag.get(CONTENT) else { return };
    let mut v: Vec<Option<Stack>> = vec![None; SLOTS];
    for e in l {
        if let Value::Compound(c) = e {
            // 中の形（BlockHash）でも保存の形（Block）でも読める
            let got = if c.get("Block").is_some() || c.get("BlockHash").is_none() {
                super::inventory::stack_from_nbt(c, t).map(|(slot, s)| (slot as usize, s)).filter(|(i, s)| *i < SLOTS && !s.is_empty() && c.int("Count").unwrap_or(0) > 0)
            } else {
                from_entry(c, t)
            };
            if let Some((i, mut s)) = got {
                s.stack_id = 0;
                v[i] = Some(s);
            }
        }
    }
    let mut tmp = Stack { id: 0, meta: 0, count: 1, block_rid: 0, nbt: Some(tag.clone()), stack_id: 0 };
    set_contents(&mut tmp, &v, t);
    *tag = tmp.nbt.unwrap_or_default();
}

/// クライアントへ送る tag（中身と重さは送らない。BDS と同じ）
pub fn strip_for_client(n: &Compound) -> Compound {
    Compound(n.0.iter().filter(|(k, _)| k != CONTENT && k != WEIGHT).cloned().collect())
}

/// 中身を送る（InventoryContent 窓 125・入れ物 63 + dyn・storage item = バンドル）
pub fn content_packet(bundle: &Stack, t: &Tables) -> Option<Vec<u8>> {
    let id = id_of(bundle)?;
    let v = contents(bundle, t);
    let mut storage = bundle.clone();
    storage.stack_id = 0;
    storage.nbt = storage.nbt.map(|n| strip_for_client(&n));
    Some(crate::proto::packets::packet(49, |w| {
        w.varu32(WINDOW).varu32(SLOTS as u32);
        for s in &v {
            super::inventory::write_instance(w, s, t);
        }
        w.u8(CONTAINER).bool(true).u32(id);
        super::inventory::write_instance(w, &Some(storage), t);
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> &'static Tables {
        static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
        T.get_or_init(|| Tables::load(&crate::data::vanilla_items()))
    }
    fn st(name: &str, count: u8) -> Stack {
        Stack { id: t().by_name(name).unwrap().id, meta: 0, count, block_rid: 0, nbt: None, stack_id: 0 }
    }

    #[test]
    fn weights() {
        let t = t();
        assert!(is_bundle(t, st("minecraft:bundle", 1).id));
        assert!(is_bundle(t, st("minecraft:red_bundle", 1).id));
        assert!(!is_bundle(t, st("minecraft:dirt", 1).id));
        assert_eq!(weight(&st("minecraft:dirt", 32), t), 32);
        assert_eq!(weight(&st("minecraft:ender_pearl", 8), t), 32);
        assert_eq!(weight(&st("minecraft:diamond_sword", 1), t), 64);
        // 入れ子のバンドル: 4 + 中身
        let mut inner = st("minecraft:bundle", 1);
        let mut v = vec![None; SLOTS];
        v[3] = Some(st("minecraft:dirt", 10));
        set_contents(&mut inner, &v, t);
        assert_eq!(weight(&inner, t), 14);
        let mut outer = vec![None; SLOTS];
        outer[0] = Some(inner);
        outer[1] = Some(st("minecraft:dirt", 50));
        assert!(check(&outer, t).is_ok());
        outer[2] = Some(st("minecraft:dirt", 1));
        assert!(check(&outer, t).is_err());
        let mut boxes = vec![None; SLOTS];
        boxes[0] = Some(st("minecraft:shulker_box", 1));
        assert!(check(&boxes, t).is_err());
    }

    #[test]
    fn contents_round_trip() {
        let t = t();
        let mut b = st("minecraft:blue_bundle", 1);
        ensure_id(&mut b);
        let mut v = vec![None; SLOTS];
        v[0] = Some(st("minecraft:ender_pearl", 7));
        v[5] = Some(st("minecraft:diamond_sword", 1));
        set_contents(&mut b, &v, t);
        let back = contents(&b, t);
        assert_eq!(back[0].as_ref().map(|s| s.count), Some(7));
        assert_eq!(back[5].as_ref().map(|s| s.id), Some(st("minecraft:diamond_sword", 1).id));
        // 保存して読み直す: bundle_id は消え、中身は残る
        let blocks = crate::data::Blocks::load();
        let saved = crate::game::inventory::stack_to_nbt(&b, 0, t, &blocks);
        let tag = saved.compound("tag").unwrap();
        assert!(tag.get(ID).is_none());
        assert_eq!(tag.int(WEIGHT), Some(28 + 64));
        let (_, loaded) = crate::game::inventory::stack_from_nbt(&saved, t).unwrap();
        assert!(id_of(&loaded).is_none());
        let again = contents(&loaded, t);
        assert_eq!(again[0].as_ref().map(|s| s.count), Some(7));
        assert!(again[5].is_some());
        // クライアントへは中身を送らない
        assert!(strip_for_client(b.nbt.as_ref().unwrap()).get(CONTENT).is_none());
    }
}
