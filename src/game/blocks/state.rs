//! ブロックの状態を読む・変える（名前と状態から、通信用のハッシュを引き直す）。
//! 状態の型（byte・int・string）は表にある元の型に合わせる。

use crate::data::Blocks;
use crate::proto::nbt::Value;

/// 状態に入れる値
#[derive(Clone, Copy, Debug)]
pub enum V<'a> {
    I(i32),
    S(&'a str),
    B(bool),
}

pub fn name(blocks: &Blocks, rid: u32) -> &str {
    blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("")
}

/// 名前から "minecraft:" を除いたもの
pub fn short(blocks: &Blocks, rid: u32) -> &str {
    let n = name(blocks, rid);
    n.strip_prefix("minecraft:").unwrap_or(n)
}

pub fn has(blocks: &Blocks, rid: u32, key: &str) -> bool {
    blocks.by_hash(rid).is_some_and(|b| b.states.get(key).is_some())
}

pub fn get_i(blocks: &Blocks, rid: u32, key: &str) -> Option<i32> {
    blocks.by_hash(rid).and_then(|b| b.states.int(key)).map(|v| v as i32)
}

pub fn get_s<'a>(blocks: &'a Blocks, rid: u32, key: &str) -> Option<&'a str> {
    blocks.by_hash(rid).and_then(|b| b.states.str(key))
}

pub fn get_b(blocks: &Blocks, rid: u32, key: &str) -> bool {
    get_i(blocks, rid, key).unwrap_or(0) != 0
}

/// 状態の一部を変えたブロック。無い組み合わせなら元のまま。無い鍵は無視する。
pub fn set(blocks: &Blocks, rid: u32, changes: &[(&str, V)]) -> u32 {
    let Some(b) = blocks.by_hash(rid) else { return rid };
    let mut st = b.states.clone();
    let mut changed = false;
    for (k, v) in changes {
        let Some(old) = st.get(k) else { continue };
        let nv = match (old, v) {
            (Value::Byte(_), V::I(i)) => Value::Byte(*i as i8),
            (Value::Byte(_), V::B(x)) => Value::Byte(*x as i8),
            (Value::Short(_), V::I(i)) => Value::Short(*i as i16),
            (Value::Int(_), V::I(i)) => Value::Int(*i),
            (Value::Int(_), V::B(x)) => Value::Int(*x as i32),
            (Value::String(_), V::S(s)) => Value::String(s.to_string()),
            _ => continue,
        };
        if *old != nv {
            st.insert(*k, nv);
            changed = true;
        }
    }
    if !changed {
        return rid;
    }
    blocks.find(&b.name, &st).map(|s| s.network_hash).unwrap_or(rid)
}

/// 名前のブロック（状態を変えて）。名前が無ければ None。
pub fn of(blocks: &Blocks, name: &str, changes: &[(&str, V)]) -> Option<u32> {
    let d = blocks.default_of(name)?;
    Some(set(blocks, d.network_hash, changes))
}

/// 同じ状態のまま名前だけ変える（lit_furnace ⇔ furnace など）。
pub fn rename(blocks: &Blocks, rid: u32, new_name: &str) -> Option<u32> {
    let b = blocks.by_hash(rid)?;
    blocks.find(new_name, &b.states).map(|s| s.network_hash)
}
