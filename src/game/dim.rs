//! 今の処理がどの次元のものか（0 地上・1 ネザー・2 エンド）。
//!
//! ワールドを触るコード（`shared.world()`）・近くの人へ配るコード（`Outbox::broadcast`・`Session::wants_chunk`）は、
//! ここで決めた次元を見る。プレイヤーの出来事・モブ・落ちている物・ブロックの更新を処理する前に `enter` で切り替え、
//! 抜けるとき（戻り値を捨てたとき）に前の次元へ戻る。何も決めていなければ地上。
//! スレッドごと（チャンクの読み出しのスレッドは使わない。あちらは ChunkPos に次元を持つ）。

use std::cell::Cell;

pub const OVERWORLD: i32 = 0;
pub const NETHER: i32 = 1;
pub const END: i32 = 2;

/// 独自の次元（registerCustomDimension）の最初の番号。BDS と同じく名前の順に 1000 から。
pub const CUSTOM_BASE: i32 = 1000;
/// 次元ごとの固定配列の数（地上・ネザー・エンド＋独自 13）。`idx` で詰めて引く。
pub const SLOTS: usize = 16;
pub const MAX_CUSTOM: usize = SLOTS - 3;

/// 独自の次元の表（startup の間に足し、`freeze` で番号を決める）。
struct Reg {
    /// 決まった表（番号 → 名前、名前は 1 度だけ leak する）
    list: Vec<(i32, &'static str, String)>,
    /// startup の間に登録された名前とパックの UUID
    pending: Vec<(String, String)>,
    frozen: bool,
}

static REG: std::sync::RwLock<Reg> = std::sync::RwLock::new(Reg { list: Vec::new(), pending: Vec::new(), frozen: false });

/// 独自の次元を登録する（startup の間だけ）。Err は ScriptAPI のエラーの名前。
pub fn register(name: &str, pack: &str) -> Result<(), &'static str> {
    let mut r = REG.write().unwrap();
    if r.frozen {
        return Err("CustomDimensionInvalidRegistryError");
    }
    if r.pending.iter().any(|(n, _)| n == name) {
        return Err("CustomDimensionAlreadyRegisteredError");
    }
    if r.pending.len() >= MAX_CUSTOM {
        return Err("CustomDimensionNameError");
    }
    r.pending.push((name.to_string(), pack.to_string()));
    Ok(())
}

/// 登録を締めて番号を決める。`saved` は前に決めた表（名前 → 番号）。戻り値は保存する表。
/// 前にある名前は前の番号、新しい名前は名前の順に「今ある最大+1（最小 1000）」。
pub fn freeze(saved: &[(String, i32)]) -> Vec<(String, i32)> {
    let mut r = REG.write().unwrap();
    if r.frozen {
        return r.list.iter().map(|(d, n, _)| (n.to_string(), *d)).collect();
    }
    r.frozen = true;
    let mut pending = std::mem::take(&mut r.pending);
    pending.sort();
    let mut table: Vec<(String, i32)> = saved.to_vec();
    let mut next = table.iter().map(|x| x.1 + 1).max().unwrap_or(CUSTOM_BASE).max(CUSTOM_BASE);
    for (n, _) in &pending {
        if !table.iter().any(|x| &x.0 == n) {
            // 番号の空き（前に使って今は無い番号）を先に埋めずに、BDS と同じく最大+1
            if next >= CUSTOM_BASE + MAX_CUSTOM as i32 {
                eprintln!("独自の次元: {n} は番号が {} を超えるので作れない（このワールドで使った独自の次元が多すぎる）", CUSTOM_BASE + MAX_CUSTOM as i32 - 1);
                continue;
            }
            table.push((n.clone(), next));
            next += 1;
        }
    }
    r.list = pending
        .into_iter()
        .filter_map(|(n, pack)| {
            let d = table.iter().find(|x| x.0 == n)?.1;
            Some((d, &*Box::leak(n.into_boxed_str()), pack))
        })
        .collect();
    r.list.retain(|x| x.0 < CUSTOM_BASE + MAX_CUSTOM as i32);
    r.list.sort_by_key(|x| x.0);
    let bits = r.list.iter().fold(0u32, |b, x| b | 1 << (x.0 - CUSTOM_BASE));
    ACTIVE.store(bits, std::sync::atomic::Ordering::Relaxed);
    table
}

/// ワールドに残す独自の次元の表（BDS の DimensionNameIdTable と同じ中身: 名前 → 番号）。
pub const TABLE_FILE: &str = "dims.json";

/// 表を読む（無ければ空）。
pub fn load_table(world: &std::path::Path) -> Vec<(String, i32)> {
    let Ok(t) = std::fs::read_to_string(world.join(TABLE_FILE)) else { return vec![] };
    let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(&t) else { return vec![] };
    let mut v: Vec<(String, i32)> = m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_i64()? as i32))).collect();
    v.sort_by_key(|x| x.1);
    v
}

/// 表を書く（変わったときだけ）。
pub fn save_table(world: &std::path::Path, table: &[(String, i32)]) {
    if table.is_empty() && !world.join(TABLE_FILE).exists() {
        return;
    }
    let m: serde_json::Map<String, serde_json::Value> = table.iter().map(|(n, d)| (n.clone(), serde_json::Value::from(*d))).collect();
    let t = serde_json::to_string_pretty(&serde_json::Value::Object(m)).unwrap_or_default();
    if std::fs::read_to_string(world.join(TABLE_FILE)).ok().as_deref() != Some(t.as_str()) {
        if let Err(e) = crate::config::write_atomic(&world.join(TABLE_FILE), t.as_bytes()) {
            eprintln!("独自の次元: 表を書けない: {e}");
        }
    }
}

/// startup が終わったら（src/script/mod.rs）: 登録を締め、番号を決めて表に残す。
pub fn finish_startup(world: Option<&std::path::Path>) {
    let saved = world.map(load_table).unwrap_or_default();
    let table = freeze(&saved);
    if let Some(w) = world {
        save_table(w, &table);
    }
    for (d, n, _) in customs() {
        eprintln!("独自の次元: {n} = {d}");
    }
}

/// 今ある独自の次元（番号・名前・パックの UUID）。
pub fn customs() -> Vec<(i32, &'static str, String)> {
    REG.read().unwrap().list.clone()
}

/// 今ある次元の番号（0, 1, 2, 独自…）。
pub fn all() -> Vec<i32> {
    let mut v = vec![OVERWORLD, NETHER, END];
    v.extend(REG.read().unwrap().list.iter().map(|x| x.0));
    v
}

/// 登録済みの独自の次元の印（bit n = 番号 1000+n）。毎 tick 引くので錠を使わない。
static ACTIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 登録済みの独自の次元か。
pub fn is_custom(dim: i32) -> bool {
    let n = dim - CUSTOM_BASE;
    (0..MAX_CUSTOM as i32).contains(&n) && ACTIVE.load(std::sync::atomic::Ordering::Relaxed) & (1 << n) != 0
}

/// 空があるか（空の光 15）。地上と独自の次元（BDS 1.26.66 で 15 を確かめた）。
pub fn has_sky(dim: i32) -> bool {
    dim == OVERWORLD || dim >= CUSTOM_BASE
}

/// 知っている次元の番号か（0〜2・登録済みの独自）。
pub fn known(dim: i32) -> bool {
    (0..3).contains(&dim) || is_custom(dim)
}

thread_local! {
    static CUR: Cell<i32> = const { Cell::new(0) };
}

/// 今の次元。
pub fn current() -> i32 {
    CUR.with(|c| c.get())
}

/// 抜けるときに前の次元へ戻す印。
#[must_use]
pub struct Enter(i32);

impl Drop for Enter {
    fn drop(&mut self) {
        CUR.with(|c| c.set(self.0));
    }
}

/// 次元を切り替える（戻り値を持っている間だけ）。
pub fn enter(dim: i32) -> Enter {
    let dim = if known(dim) { dim } else { OVERWORLD };
    let prev = CUR.with(|c| c.replace(dim));
    Enter(prev)
}

/// 次元ごとの固定配列の番号（0〜2、独自の次元は番号 1000+n → 3+n、知らない番号は地上の 0）。
/// 独自の次元は番号から計算で決まるので、ワールドの見方（Shared.worlds）を起動の最初に SLOTS 本作っておける。
pub fn idx(dim: i32) -> usize {
    if (0..3).contains(&dim) {
        return dim as usize;
    }
    if is_custom(dim) { (dim - CUSTOM_BASE) as usize + 3 } else { 0 }
}

/// その slot を使っているか（地上・ネザー・エンドはいつも、独自の次元は登録済みのときだけ）
pub fn slot_used(slot: usize) -> bool {
    slot < 3 || is_custom(of_slot(slot))
}

/// slot → 次元の番号（idx の逆。登録されていなくても計算で返す）
pub fn of_slot(slot: usize) -> i32 {
    if slot < 3 { slot as i32 } else { CUSTOM_BASE + (slot - 3) as i32 }
}

/// コマンドの名前（overworld・nether・the_end）→ 番号
pub fn by_name(n: &str) -> Option<i32> {
    match n.trim_start_matches("minecraft:") {
        "overworld" => Some(OVERWORLD),
        "nether" | "the_nether" => Some(NETHER),
        "the_end" | "end" => Some(END),
        _ => {
            let full = if n.contains(':') { n.to_string() } else { format!("minecraft:{n}") };
            REG.read().unwrap().list.iter().find(|x| x.1 == full || x.1 == n).map(|x| x.0)
        }
    }
}

/// 次元の名前（地上・ネザー・エンドは minecraft: を付けない短い名前、独自は登録した名前）
pub fn name(d: i32) -> &'static str {
    match d {
        NETHER => "nether",
        END => "the_end",
        d if d >= CUSTOM_BASE => REG.read().unwrap().list.iter().find(|x| x.0 == d).map(|x| x.1).unwrap_or("overworld"),
        _ => "overworld",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enter_restores() {
        assert_eq!(current(), 0);
        {
            let _a = enter(1);
            assert_eq!(current(), 1);
            {
                let _b = enter(2);
                assert_eq!(current(), 2);
            }
            assert_eq!(current(), 1);
        }
        assert_eq!(current(), 0);
    }
}
