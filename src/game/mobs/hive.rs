//! 巣・養蜂箱の中のミツバチ（ブロックエンティティ Beehive の Occupants）。
//!
//! BDS 1.26.70.3 で見た形（tools/use-cmp の手順で、巣に入れて LevelDB を読んだ・シルクタッチで取ったアイテムを見た）:
//! - ブロックエンティティ: {BlockEntityVersion:0（int）, Occupants:[…], ShouldSpawnBees:0b, id:"Beehive", x y z}
//! - Occupants の 1 つ: {ActorIdentifier:"minecraft:bee<>", SaveData:{ミツバチの NBT。蜜は properties の minecraft:has_nectar}, TicksLeftToStay:int}
//! - シルクタッチで壊した巣のアイテムの tag: {Occupants:[同じもの]}（ほかの欄なし）。置くとブロックエンティティに戻り、時間が来たら出てくる。
//! - シルクタッチでなく壊すと、中のハチは外に出て壊した人に怒る（mob.warning）。巣のアイテムは空。
//! - 出入りの音は block.beehive.enter・block.beehive.exit（ブロックの角）。出る所は巣の前のマスの真ん中（高さ +0.5）。
//! - 止めて起こし直しても中のハチは残り、昼になれば出てくる。
//! 巣の中にいる間は KDS でもモブを消して、この記録だけを持つ（前はメモリの中だけだったので、止めると消えていた）。

use super::spots::P;
use super::*;
use crate::game::blocks::state::{self, V};
use crate::proto::nbt::{Compound, Value};

/// 1 つの巣に入れる数
pub const MAX: usize = 3;
/// ブロックエンティティの id
pub const ID: &str = "Beehive";

pub fn is_hive(n: &str) -> bool {
    matches!(n, "beehive" | "bee_nest")
}

/// 置いた・setblock した巣の最初の姿（occ はアイテムの tag の Occupants）
pub fn new_be(occ: Option<&Value>) -> Compound {
    let mut be = Compound::new();
    be.insert("BlockEntityVersion", Value::Int(0));
    if let Some(Value::List(_, l)) = occ {
        if !l.is_empty() {
            be.insert("Occupants", Value::List(10, l.clone()));
        }
    }
    be.insert("ShouldSpawnBees", Value::Byte(0));
    be.insert("id", Value::String(ID.into()));
    be
}

/// 中のハチの並び（無ければ空）
pub fn occupants(be: &Compound) -> Vec<Compound> {
    match be.get("Occupants") {
        Some(Value::List(_, l)) => l.iter().filter_map(|v| if let Value::Compound(c) = v { Some(c.clone()) } else { None }).collect(),
        _ => vec![],
    }
}

fn set_occupants(be: &mut Compound, list: Vec<Compound>) {
    if list.is_empty() {
        be.0.retain(|(k, _)| k != "Occupants");
    } else {
        be.insert("Occupants", Value::List(10, list.into_iter().map(Value::Compound).collect()));
    }
}

/// 巣のブロックエンティティ（無い・違うものなら None）
pub fn read(shared: &Shared, p: P) -> Option<Compound> {
    let w = shared.world()?;
    w.block_entity(p, &shared.blocks, shared.fallback_block).filter(|b| b.str("id") == Some(ID))
}

fn write(shared: &Shared, p: P, be: Compound) {
    if let Some(w) = shared.world() {
        w.set_block_entity(p, Some(be), &shared.blocks, shared.fallback_block);
    }
}

fn ticks_left(o: &Compound) -> i64 {
    o.int("TicksLeftToStay").unwrap_or(0)
}

/// 蜜を持っているか（SaveData の properties の minecraft:has_nectar）
fn has_nectar(save: Option<&Compound>) -> bool {
    save.and_then(|s| s.compound("properties")).and_then(|p| p.int("minecraft:has_nectar")).unwrap_or(0) != 0
}

/// ミツバチが巣に入る（bee_tick から）。入れたら true（モブは消してある）。いっぱいなら false。
pub fn enter(m: &mut Mobs, shared: &Shared, rid: u64, h: P, stay: i64, out: &mut Outbox) -> bool {
    let Some(mb) = m.list.get(&rid) else { return false };
    let be_now = read(shared, h);
    let mut list = be_now.as_ref().map(occupants).unwrap_or_default();
    if list.len() >= MAX {
        return false;
    }
    let tags = shared.ws.entity_tags.lock().unwrap().get(&rid).cloned().unwrap_or_default();
    let mut save = super::mob_nbt(mb, &tags, Some(shared), &HashMap::new(), &[]);
    let mut props = save.compound("properties").cloned().unwrap_or_default();
    props.insert("minecraft:has_nectar", Value::Byte(mb.ai.x.flag as i8));
    save.insert("properties", Value::Compound(props));
    let id = mb.def().id.clone();
    let mut o = Compound::new();
    o.insert("ActorIdentifier", Value::String(format!("{id}<>")));
    o.insert("SaveData", Value::Compound(save));
    o.insert("TicksLeftToStay", Value::Int(stay.clamp(0, i32::MAX as i64) as i32));
    list.push(o);
    let mut be = be_now.unwrap_or_else(|| new_be(None));
    set_occupants(&mut be, list);
    write(shared, h, be);
    let viewers = mb.viewers.clone();
    send_to(out, &viewers, &mob_sound("block.beehive.enter", [h[0] as f32, h[1] as f32, h[2] as f32], ""));
    m.stow(shared, rid, out); // 巣箱の記録（SaveData）に書いた。出てくるとき同じ番号に戻る
    true
}

/// 記録から 1 匹出す（at に・向き yaw）。出したモブの番号。
fn spawn_one(m: &mut Mobs, shared: &Shared, o: &Compound, at: [f32; 3], yaw: f32) -> Option<u64> {
    let save = o.compound("SaveData");
    let id = save.and_then(|s| s.str("identifier")).map(String::from).or_else(|| o.str("ActorIdentifier").map(|a| a.split('<').next().unwrap_or(a).to_string())).unwrap_or_else(|| "minecraft:bee".into());
    let def = tables().find(&id).or_else(|| tables().find("minecraft:bee"))?;
    let rid = match save {
        Some(c) => {
            // 前と同じ番号で（BDS から来たものは負の数なので新しい番号）
            m.reuse_rid = c.int("UniqueID").filter(|&u| u > 0).map(|u| u as u64);
            m.restore_one(shared, def, c, at)
        }
        None => m.spawn(shared, def, at, yaw, true),
    };
    let b = m.list.get_mut(&rid)?;
    b.pos = at;
    b.persistent = true;
    // 蜜は巣に置いてきた
    if b.ai.x.flag || b.ai.x.prop != 0 {
        b.ai.x.flag = false;
        b.ai.x.prop = 0;
        b.meta_dirty = true;
    }
    Some(rid)
}

/// 1 秒に 1 回（newmob の blocks_tick）: 中のハチの残りを dt 減らし、昼で晴れていれば（sky >= 8）時間の来たものを巣の前へ出す。
/// 蜜を持って入ったハチが出ると honey_level +1（5 まで）。
#[allow(clippy::too_many_arguments)]
pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, p: P, rid: u32, sky: i32, dt: i64) {
    let Some(mut be) = read(shared, p) else { return };
    let mut list = occupants(&be);
    if list.is_empty() {
        return;
    }
    let mut changed = false;
    for o in list.iter_mut() {
        let t = ticks_left(o);
        if t > 0 {
            o.insert("TicksLeftToStay", Value::Int((t - dt).max(0) as i32));
            changed = true;
        }
    }
    let mut out_now = vec![];
    // 夜と雨の間は出ない
    if sky >= 8 {
        let (stay, go): (Vec<Compound>, Vec<Compound>) = list.into_iter().partition(|o| ticks_left(o) > 0);
        list = stay;
        out_now = go;
    }
    if !out_now.is_empty() {
        changed = true;
    }
    if changed {
        set_occupants(&mut be, list);
        write(shared, p, be);
    }
    if out_now.is_empty() {
        return;
    }
    let mut level = state::get_i(&shared.blocks, rid, "honey_level").unwrap_or(0);
    // 巣の前（direction: 0 南・1 西・2 北・3 東）。BDS 1.26.70.3 はそのマスの真ん中・高さ +0.5 に出す
    let dir = state::get_i(&shared.blocks, rid, "direction").unwrap_or(0);
    let front = match dir {
        1 => [p[0] - 1, p[1], p[2]],
        2 => [p[0], p[1], p[2] - 1],
        3 => [p[0] + 1, p[1], p[2]],
        _ => [p[0], p[1], p[2] + 1],
    };
    let at = [front[0] as f32 + 0.5, front[1] as f32 + 0.5, front[2] as f32 + 0.5];
    for o in out_now {
        if has_nectar(o.compound("SaveData")) {
            level = (level + 1).min(5);
        }
        if let Some(r) = spawn_one(m, shared, &o, at, rng.f32() * 360.0) {
            if let Some(b) = m.list.get_mut(&r) {
                b.ai.x.home = Some(p);
                b.ai.x.cd = b.age + 200;
            }
        }
        out.broadcast(sessions, &mob_sound("block.beehive.exit", [p[0] as f32, p[1] as f32, p[2] as f32], ""), None);
    }
    let r2 = state::set(&shared.blocks, rid, &[("honey_level", V::I(level))]);
    if r2 != rid {
        if let Some(w) = shared.world() {
            if w.set_block(p, r2, &shared.blocks, shared.air, shared.fallback_block) {
                out.broadcast(sessions, &pk::update_block(p, r2), None);
            }
        }
    }
}

/// 中のハチを全部出す（巣が壊れた・焚き火なしでハチミツを取った）。angry_at がいればその人に怒る。
/// be は巣のブロックエンティティ（壊れたときはもう消えている記録）。出したモブの番号。
pub fn release_all(m: &mut Mobs, shared: &Shared, p: P, be: &Compound, angry_at: Option<ConnId>, rng: &mut Rng) -> Vec<u64> {
    let mut v = vec![];
    let c = [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5];
    for o in occupants(be) {
        if let Some(r) = spawn_one(m, shared, &o, [c[0], c[1] + 0.6, c[2]], rng.f32() * 360.0) {
            if let Some(b) = m.list.get_mut(&r) {
                b.ai.target = angry_at;
                b.ai.x.home = Some(p);
            }
            v.push(r);
        }
    }
    v
}

/// 巣に残っている中身を空にして全部出す（ブロックはそのまま。ハチミツを取って怒らせたとき）
pub fn release_from_block(m: &mut Mobs, shared: &Shared, p: P, angry_at: Option<ConnId>, rng: &mut Rng) -> Vec<u64> {
    let Some(mut be) = read(shared, p) else { return vec![] };
    if occupants(&be).is_empty() {
        return vec![];
    }
    let v = release_all(m, shared, p, &be, angry_at, rng);
    set_occupants(&mut be, vec![]);
    write(shared, p, be);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn be_shape() {
        let mut o = Compound::new();
        o.insert("ActorIdentifier", Value::String("minecraft:bee<>".into()));
        o.insert("SaveData", Value::Compound(Compound::new().with("properties", Value::Compound(Compound::new().with("minecraft:has_nectar", Value::Byte(1))))));
        o.insert("TicksLeftToStay", Value::Int(600));
        let tag = Value::List(10, vec![Value::Compound(o)]);
        let mut be = new_be(Some(&tag));
        assert_eq!(be.str("id"), Some("Beehive"));
        assert_eq!(be.int("BlockEntityVersion"), Some(0));
        assert_eq!(be.int("ShouldSpawnBees"), Some(0));
        let l = occupants(&be);
        assert_eq!(l.len(), 1);
        assert!(has_nectar(l[0].compound("SaveData")));
        assert_eq!(ticks_left(&l[0]), 600);
        set_occupants(&mut be, vec![]);
        assert!(be.get("Occupants").is_none());
        assert!(occupants(&new_be(None)).is_empty());
    }
}
