//! 選ぶ（ピック・真ん中クリック）: BDS 1.26.66 と同じ物を、同じ持ち替えで渡す。
//!
//! - ブロック（統合版 BlockPickRequest 34・Java PICK_ITEM_FROM_BLOCK）: ブロック → アイテムは data/vanilla/1.26.66/pick.tsv
//!   （BDS で全部のブロックを置いて選んだ結果のうち、名前が違うもの・何も渡さないもの。tools/gt-join の pick モード）。
//!   表に無いものは同じ名前のアイテム。ベッドは色（ブロックエンティティの color）を meta に、旗は Base を meta に。
//!   額縁は中に物があれば中の物（運営の指定。Java のバニラと同じ。BDS で物入りの額縁は確かめられていない）、無ければ額縁。
//!   NBT つき（Ctrl・クリエイティブだけ）: ブロックエンティティ（id・x・y・z・isMovable を除く）と display.Lore ["(+DATA)"]（BDS と同じ）。
//! - エンティティ（統合版 ActorPickRequest 35・Java PICK_ITEM_FROM_ENTITY）: モブ → スポーンエッグ（独自モブはアドオンの
//!   <id>_spawn_egg）、絵画 → 絵画、トロッコ・ボート → それぞれ、エンドクリスタル → エンドクリスタル。
//!   投げた物・飛んでいる物・落ちている物・経験値のオーブ・TNT・防具立ては何も渡さない（BDS で確かめた。運営の指定）。
//! - 持ち替え（BDS で確かめた）: ホットバーにあればそこを選ぶ。入れる欄は、手の欄が空ならそこ、でなければホットバーの
//!   最初の空き、空きが無ければ手の欄。持ち物（ホットバーの外）にあれば、その欄と入れ替えて選ぶ。どこにも無ければ
//!   クリエイティブだけその欄へ入れる（元の物は持ち物の空きへ移す）。サバイバルで持っていなければ何もしない。

use super::inventory::Inv;
use super::items::Stack;
use super::session::{Event, Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets as pk;
use std::collections::HashMap;

/// BDS の表（ブロック → アイテム。"-" は何も渡さない。"名前:meta" は meta つき）
fn table() -> &'static HashMap<String, Option<(String, u32)>> {
    static T: std::sync::OnceLock<HashMap<String, Option<(String, u32)>>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        for line in include_str!("../../data/vanilla/1.26.66/pick.tsv").lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut it = line.split('\t');
            let (Some(b), Some(i)) = (it.next(), it.next()) else { continue };
            let v = if i == "-" {
                None
            } else {
                let (n, meta) = match i.rsplit_once(':') {
                    Some((n, m)) if !m.is_empty() && m.chars().all(|c| c.is_ascii_digit()) => (full(n), m.parse().unwrap_or(0)),
                    _ => (full(i), 0),
                };
                Some((n, meta))
            };
            m.insert(full(b), v);
        }
        m
    })
}

fn full(n: &str) -> String {
    if n.contains(':') {
        n.to_string()
    } else {
        format!("minecraft:{n}")
    }
}

fn stack_of(shared: &Shared, name: &str, meta: u32) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta, count: 1, block_rid: shared.tables.item_block(name, meta), nbt: None, stack_id: 0 })
}

/// ブロック → 選んだときのアイテム（None は何も渡さない）
pub fn block_item(shared: &Shared, rid: u32, be: Option<&Compound>, with_data: bool) -> Option<Stack> {
    if rid == shared.air {
        return None;
    }
    let name = super::blocks::state::name(&shared.blocks, rid).to_string();
    // 額縁: 中の物
    if matches!(name.as_str(), "minecraft:frame" | "minecraft:glow_frame") {
        if let Some(mut st) = be.and_then(|b| b.compound("Item")).and_then(|i| super::inventory::stack_from_nbt(i, &shared.tables)).map(|(_, s)| s).filter(|s| !s.is_empty()) {
            st.count = 1;
            st.stack_id = 0;
            return Some(st);
        }
    }
    let mut st = match table().get(&name) {
        Some(None) => return None,
        Some(Some((item, meta))) => stack_of(shared, item, *meta)?,
        None => shared.tables.pick_item(rid, &shared.blocks)?,
    };
    // 色（ベッド・旗）はブロックエンティティから
    match name.as_str() {
        "minecraft:bed" => st.meta = be.and_then(|b| b.int("color")).unwrap_or(0) as u32,
        "minecraft:standing_banner" | "minecraft:wall_banner" => {
            st.meta = be.and_then(|b| b.int("Base")).unwrap_or(0) as u32;
            // 模様は Ctrl なしでも付く（旗のアイテムの形: Patterns・Type）
            if let Some(b) = be.filter(|_| !with_data) {
                let mut tag = Compound::new();
                for k in ["Patterns", "Type"] {
                    // 模様の無い旗の空の Patterns は付けない（作った旗と重ならなくなる）
                    if let Some(v) = b.get(k).filter(|v| !matches!(v, Value::List(_, l) if l.is_empty())) {
                        tag.insert(k, v.clone());
                    }
                }
                if !tag.0.is_empty() {
                    st.nbt = Some(tag);
                }
            }
        }
        _ => {}
    }
    if with_data {
        if let Some(b) = be {
            let mut tag = Compound::new();
            for (k, v) in b.0.iter() {
                if !matches!(k.as_str(), "id" | "x" | "y" | "z" | "isMovable") {
                    tag.insert(k.clone(), v.clone());
                }
            }
            let mut display = Compound::new();
            display.insert("Lore", Value::List(8, vec![Value::String("(+DATA)".into())]));
            tag.insert("display", Value::Compound(display));
            st.nbt = Some(tag);
        }
    }
    Some(st)
}

/// エンティティの名前（と木の種類など）→ 選んだときのアイテムの名前（None は何も渡さない）
pub fn entity_item_name(id: &str, has_item: &dyn Fn(&str) -> bool) -> Option<String> {
    let short = id.strip_prefix("minecraft:").unwrap_or(id);
    // 投げた物・飛んでいる物・落ちている物・TNT・防具立てなど（BDS は何も渡さない）
    const NONE: &[&str] = &[
        "item", "xp_orb", "experience_orb", "arrow", "snowball", "egg", "ender_pearl", "splash_potion", "lingering_potion", "xp_bottle", "thrown_trident",
        "wind_charge_projectile", "breeze_wind_charge_projectile", "fireball", "small_fireball", "dragon_fireball", "wither_skull", "wither_skull_dangerous",
        "fireworks_rocket", "shulker_bullet", "llama_spit", "fishing_hook", "eye_of_ender_signal", "evocation_fang", "lightning_bolt", "area_effect_cloud",
        "falling_block", "tnt", "armor_stand", "leash_knot", "ominous_item_spawner", "player", "npc", "agent", "tripod_camera", "chalkboard",
        "moving_block", "balloon", "ice_bomb", "elixir", "camera",
    ];
    if id.starts_with("minecraft:") && NONE.contains(&short) {
        return None;
    }
    match id {
        "minecraft:painting" => return Some("minecraft:painting".into()),
        "minecraft:ender_crystal" => return Some("minecraft:end_crystal".into()),
        "minecraft:minecart" | "minecraft:chest_minecart" | "minecraft:hopper_minecart" | "minecraft:tnt_minecart" | "minecraft:command_block_minecart" => {
            return Some(id.into());
        }
        _ => {}
    }
    // スポーンエッグ（村人・村人ゾンビは _v2 を外した名前）
    let base = id.strip_suffix("_v2").unwrap_or(id);
    let egg = format!("{base}_spawn_egg");
    if has_item(&egg) {
        return Some(egg);
    }
    None
}

/// 統合版・Java 共通: ブロックを選ぶ
pub fn block(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, p: [i32; 3], with_data: bool, out: &mut super::players::Outbox) {
    let Some(w) = shared.world() else { return };
    let rid = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let Some(me) = sessions.get_mut(&id) else { return };
    let with_data = with_data && me.game_mode == 1;
    let be = w.block_entity(p, &shared.blocks, shared.fallback_block);
    let Some(st) = block_item(shared, rid, be.as_ref(), with_data) else { return };
    if debug() {
        eprintln!("選ぶ: {} が {:?} の {} → {}:{}（NBT {with_data}）", me.identity.display_name, p, super::blocks::state::name(&shared.blocks, rid), shared.tables.name(st.id), st.meta);
    }
    give(me, st, out, id);
}

/// 統合版・Java 共通: エンティティを選ぶ（rid は統合版の runtime id = unique id）
pub fn entity(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, ents: &super::entities::Entities, id: ConnId, rid: u64, out: &mut super::players::Outbox) {
    let Some(m) = ents.mobs.list.get(&rid) else { return };
    let d = m.def();
    let name = match d.vehicle {
        Some(_) if matches!(d.id.as_str(), "minecraft:boat" | "minecraft:chest_boat") => super::mobs::ride::vehicle_drop(m),
        _ => entity_item_name(&d.id, &|n| shared.tables.by_name(n).is_some()),
    };
    let Some(me) = sessions.get_mut(&id) else { return };
    if debug() {
        eprintln!("選ぶ: {} が {} ({rid}) → {:?}", me.identity.display_name, d.id, name);
    }
    let Some(st) = name.and_then(|n| stack_of(shared, &n, 0)) else { return };
    give(me, st, out, id);
}

fn same(a: &Stack, b: &Stack) -> bool {
    a.id == b.id && a.meta == b.meta && (b.nbt.is_none() || crate::proto::nbt::same_item_nbt(&a.nbt, &b.nbt))
}

/// 持ち替え（BDS と同じ順）
pub fn give(me: &mut Session, st: Stack, out: &mut super::players::Outbox, id: ConnId) {
    let held = me.inv.held_slot as usize;
    let mut select = |me: &mut Session, i: usize| {
        me.inv.held_slot = i as u8;
        out.push(id, pk::player_hotbar(i as u32));
        me.events.push(Event::Equipment);
    };
    // ホットバーにある
    if let Some(i) = (0..9).find(|&i| me.inv.main[i].as_ref().is_some_and(|x| same(x, &st))) {
        select(me, i);
        return;
    }
    let target = if me.inv.main[held].is_none() { held } else { (0..9).find(|&i| me.inv.main[i].is_none()).unwrap_or(held) };
    // 持ち物（ホットバーの外）にある → ホットバーへ（空きが無ければ手の欄と入れ替える）
    if let Some(j) = (9..me.inv.main.len()).find(|&j| me.inv.main[j].as_ref().is_some_and(|x| same(x, &st))) {
        let a = me.inv.main[target].clone();
        let b = me.inv.main[j].clone();
        me.inv.set(Inv::Main, target, b);
        me.inv.set(Inv::Main, j, a);
        me.resend_slot(target);
        me.resend_slot(j);
        select(me, target);
        return;
    }
    if me.game_mode != 1 {
        return;
    }
    // クリエイティブ: 入れる。手の欄に物があれば持ち物の空きへ移す（空きが無ければ上書き）
    if let Some(old) = me.inv.main[target].clone() {
        if let Some(j) = (9..me.inv.main.len()).find(|&j| me.inv.main[j].is_none()) {
            me.inv.set(Inv::Main, j, Some(old));
            me.resend_slot(j);
        }
    }
    me.inv.set(Inv::Main, target, Some(st));
    me.resend_slot(target);
    select(me, target);
}

fn debug() -> bool {
    std::env::var_os("KARO_DEBUG").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_items() {
        let items = ["minecraft:cow_spawn_egg", "minecraft:villager_spawn_egg", "minecraft:zombie_villager_spawn_egg", "karo:boss_spawn_egg"];
        let has = |n: &str| items.contains(&n);
        assert_eq!(entity_item_name("minecraft:cow", &has).as_deref(), Some("minecraft:cow_spawn_egg"));
        assert_eq!(entity_item_name("minecraft:villager_v2", &has).as_deref(), Some("minecraft:villager_spawn_egg"));
        assert_eq!(entity_item_name("minecraft:zombie_villager_v2", &has).as_deref(), Some("minecraft:zombie_villager_spawn_egg"));
        assert_eq!(entity_item_name("karo:boss", &has).as_deref(), Some("karo:boss_spawn_egg"));
        assert_eq!(entity_item_name("karo:nothing", &has), None);
        assert_eq!(entity_item_name("minecraft:painting", &has).as_deref(), Some("minecraft:painting"));
        assert_eq!(entity_item_name("minecraft:ender_crystal", &has).as_deref(), Some("minecraft:end_crystal"));
        assert_eq!(entity_item_name("minecraft:chest_minecart", &has).as_deref(), Some("minecraft:chest_minecart"));
        for n in ["snowball", "egg", "ender_pearl", "splash_potion", "arrow", "thrown_trident", "wind_charge_projectile", "fireball", "fireworks_rocket", "item", "xp_orb", "tnt", "armor_stand"] {
            assert_eq!(entity_item_name(&format!("minecraft:{n}"), &has), None, "{n}");
        }
    }

    #[test]
    fn table_parses() {
        let t = table();
        assert_eq!(t.get("minecraft:redstone_wire"), Some(&Some(("minecraft:redstone".to_string(), 0))));
        assert_eq!(t.get("minecraft:wheat"), Some(&Some(("minecraft:wheat_seeds".to_string(), 0))));
        assert_eq!(t.get("minecraft:fire"), Some(&None));
    }
}
