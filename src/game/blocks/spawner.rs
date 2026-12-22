//! モンスタースポナー（mob_spawner）のブロック側: ブロックエンティティ（MobSpawner）の既定の値、スポーンエッグで中のモブを変える、
//! 壊したときの経験値（15〜43）。湧かせるのは src/game/mobs/spawner.rs。
//!
//! 既定の値は BDS 1.26.30 で /setblock mob_spawner した直後の BlockActorData（12/8 撮影）:
//! Delay 20・MinSpawnDelay 200・MaxSpawnDelay 800・SpawnCount 4・MaxNearbyEntities 6・RequiredPlayerRange 16・SpawnRange 4・
//! DisplayEntityWidth 0.8・DisplayEntityHeight 1.8・DisplayEntityScale 1・EntityIdentifier ""（空）。
//! 中のモブが回る見た目はクライアントが EntityIdentifier から描く。
//! スポーンエッグはクリエイティブだけ（トライアルスポナーにも当てられる。spawn_data の TypeId を書く）（サバイバルではふつうにモブが出る）。BDS では右クリックが撮れていないので dragonfly・Java に合わせた。
use super::*;

pub const ID: &str = "MobSpawner";

/// 既定の値のブロックエンティティ（mob は "" なら空のスポナー）
pub fn defaults(mob: &str) -> Compound {
    let mut c = Compound::new();
    c.insert("id", Value::String(ID.into()));
    c.insert("EntityIdentifier", Value::String(mob.into()));
    c.insert("Delay", Value::Short(20));
    c.insert("MinSpawnDelay", Value::Short(200));
    c.insert("MaxSpawnDelay", Value::Short(800));
    c.insert("SpawnCount", Value::Short(4));
    c.insert("MaxNearbyEntities", Value::Short(6));
    c.insert("RequiredPlayerRange", Value::Short(16));
    c.insert("SpawnRange", Value::Short(4));
    let (w, h) = size_of(mob);
    c.insert("DisplayEntityWidth", Value::Float(w));
    c.insert("DisplayEntityHeight", Value::Float(h));
    c.insert("DisplayEntityScale", Value::Float(1.0));
    c
}

/// モブの幅・高さ（分からなければ BDS の既定 0.8×1.8）
fn size_of(mob: &str) -> (f32, f32) {
    let t = crate::game::mobs::tables();
    t.find(mob).map(|i| (t.defs[i].width, t.defs[i].height)).unwrap_or((0.8, 1.8))
}

/// 足りない値を既定で埋めた MobSpawner（ワールド生成・構造物の中身は一部しか書いていないことがある）
pub fn filled(be: Option<Compound>) -> Compound {
    let mut be = be.filter(|b| b.str("id") == Some(ID)).unwrap_or_else(|| defaults(""));
    let d = defaults(be.str("EntityIdentifier").unwrap_or(""));
    for (k, v) in d.0 {
        if be.get(&k).is_none() {
            be.insert(&k, v);
        }
    }
    be
}

/// スポーンエッグを当てた（クリエイティブ）。当てたら true
#[allow(clippy::too_many_arguments)]
pub(super) fn use_egg(c: &Ctx, sessions: &HashMap<ConnId, Session>, id: ConnId, p: [i32; 3], rid: u32, held: Option<&Stack>, out: &mut Outbox) -> bool {
    let s = c.shared;
    let trial = c.name(rid) == "trial_spawner";
    if c.name(rid) != "mob_spawner" && !trial {
        return false;
    }
    let Some(h) = held.filter(|h| !h.is_empty()) else { return false };
    let Some(mob) = s.tables.name(h.id).strip_suffix("_spawn_egg") else { return false };
    let me = &sessions[&id];
    // 統合版はサバイバルでも卵で中身を変えられる（BDS 1.26.70.3 で確かめた。卵は減らない・Delay は 20 になる）
    if crate::game::mobs::tables().find(mob).is_none() {
        return false;
    }
    if !crate::game::players::may_edit(me, s, p) {
        return true;
    }
    if trial {
        // トライアルスポナー: spawn_data の TypeId（構造物の生成と同じ形。mobs/trial.rs が読む）
        let mut be = c.w.block_entity(p, &s.blocks, s.fallback_block).unwrap_or_default();
        be.insert("id", Value::String("TrialSpawner".into()));
        let mut sd = Compound::new();
        sd.insert("TypeId", Value::String(mob.into()));
        be.insert("spawn_data", Value::Compound(sd));
        c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
        out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
        return true;
    }
    let mut be = filled(c.w.block_entity(p, &s.blocks, s.fallback_block));
    be.insert("EntityIdentifier", Value::String(mob.into()));
    // 表示の大きさは変えない（BDS 1.26.70.3: ブタの卵でも 0.8×1.8 のまま）
    be.insert("Delay", Value::Short(20));
    c.w.set_block_entity(p, Some(be.clone()), &s.blocks, s.fallback_block);
    out.broadcast(sessions, &block_actor_data(p, &with_pos(&be, p)), None);
    crate::game::mobs::spawner::changed(p);
    true
}

/// 表（BlockProps.xp）に入らない、壊したときの経験値（サバイバル）。BDS 1.26.70.3 で模擬プレイヤーに壊させた（12/22 par-loot）:
/// - モンスタースポナー: 15 + 0〜14 + 0〜14（Java の SpawnerBlock）。ツルハシのときだけ（素手は 0）、シルクタッチでも出る
/// - 自然に生えたクリーキングハート: 20〜24。道具・シルクタッチを問わない
pub fn break_xp(name: &str, natural: bool, pickaxe: bool, rng: &mut Rng) -> i32 {
    match name {
        "minecraft:mob_spawner" if pickaxe => 15 + rng.range(0, 14) + rng.range(0, 14),
        "minecraft:creaking_heart" if natural => rng.range(20, 24),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xp_range() {
        let mut r = Rng::new();
        for _ in 0..500 {
            let x = break_xp("minecraft:mob_spawner", false, true, &mut r);
            assert!((15..=43).contains(&x));
        }
        assert_eq!(break_xp("minecraft:mob_spawner", false, false, &mut r), 0);
        assert_eq!(break_xp("minecraft:stone", false, true, &mut r), 0);
    }
}
