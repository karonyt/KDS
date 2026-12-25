//! 飛ぶ物（矢・トライデント・火の玉・投げた物・エンダーアイ・花火・TNT）を Java の人に見せる（釣りの浮きは ents.rs）。ents.rs の sync がこの一覧を見えるものに足す。
//! 動かすのは統合版と同じ処理（game/mobs/arrows.rs・thrown.rs・fishing.rs・firework.rs・tnt.rs）。ここは見えるものの一覧を作るだけ。
//! - 種類は統合版の名前から（entities.tsv: thrown_trident → trident・fishing_hook → fishing_bobber など）。
//! - ADD_ENTITY の data: 矢・トライデント・火の玉は撃った人のエンティティ番号。
//! - 向き: Java の飛ぶ物は yRot = atan2(vx, vz)・xRot = atan2(vy, 水平)（Projectile.shoot と同じ。人の向きとは符号が逆。BDS の矢も同じ）。
//! - 種類ごとの見た目（entity data）は Look と put: 会心と効能の粒・刺さっているか・エンチャントの光・投げた物の色・花火の星・
//!   青い頭蓋骨・TNT の残り。12/25 までは送っておらず、ポーションの色も花火の星も出なかった。
use super::data::JavaData;
use super::meta::Meta;
use super::play::{jitem, write_slot};
use crate::game::effects;
use crate::game::items::Stack;
use crate::game::mobs::Mobs;
use crate::game::mobs::arrows::Arrow;
use crate::game::mobs::thrown::Kind;
use crate::game::session::Shared;
use crate::proto::nbt::Compound;

/// 種類ごとの見た目
#[derive(Clone, Copy)]
pub(crate) enum Look<'a> {
    Plain,
    /// 矢: 会心・効能の粒の色（-1 = なし）・刺さっている
    Arrow(bool, i32, bool),
    /// トライデント: エンチャントの光・刺さっている
    Trident(bool, bool),
    /// 青いウィザーの頭蓋骨
    Blue,
    /// 投げた物（統合版の物の名前と番号）
    Item(&'static str, u32),
    /// 花火: 物の tag（星）・斜めに撃った
    Rocket(Option<&'a Compound>, bool),
    /// 火の付いた TNT の残り（tick）
    Tnt(u32),
}

pub(crate) struct Shot<'a> {
    pub rid: u64,
    pub name: &'static str,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub data: i32,
    /// 落ちるブロック: 統合版のブロックの番号（ADD_ENTITY の data は Java のブロックの状態の番号。ents.rs が直す）
    pub block: Option<u32>,
    pub look: Look<'a>,
}

fn arrow_look(a: &Arrow) -> Look<'static> {
    match (a.ex.fireball, &a.ex.trident) {
        (7, _) => Look::Blue,
        (1.., _) => Look::Plain,
        (0, Some(t)) => Look::Trident(!crate::game::survival::enchantments(&t.item).is_empty(), a.stuck),
        (0, None) => {
            // 効能付きの矢の番号は、ポーションの番号 + 1（arrows.rs の tip）
            let colour = match a.ex.tip {
                n @ 2.. if !effects::potion_effects(n - 1).is_empty() => effects::potion_colour(n - 1),
                _ => -1,
            };
            Look::Arrow(a.shooter.is_some_and(|s| s.1), colour, a.stuck)
        }
    }
}

fn thrown_look(k: Kind) -> Look<'static> {
    match k {
        Kind::Potion(meta, false) => Look::Item("minecraft:splash_potion", meta),
        Kind::Potion(meta, true) => Look::Item("minecraft:lingering_potion", meta),
        Kind::Egg(1) => Look::Item("minecraft:brown_egg", 0),
        Kind::Egg(2) => Look::Item("minecraft:blue_egg", 0),
        _ => Look::Plain,
    }
}

/// entity data を書く（ents.rs から）。飛んでいる間に変わらない物は、見え始めた時（fresh）だけ
pub(crate) fn put(m: &mut Meta, data: &JavaData, shared: &Shared, look: Look, fresh: bool) {
    let item = |m: &mut Meta, key: &str, name: &str, meta: u32, nbt: Option<Compound>| {
        let Some(id) = shared.tables.by_name(name).map(|i| i.id) else { return };
        let it = jitem(data, shared, Some(&Stack { id, meta, count: 1, block_rid: 0, nbt, stack_id: 0 }));
        m.item(key, |w| write_slot(w, it));
    };
    match look {
        Look::Arrow(crit, colour, stuck) => {
            // flags の 1 = 会心（AbstractArrow.setCritArrow。刺さると消える）
            m.byte("flags", (crit && !stuck) as u8).boolean("in_ground", stuck).int("effect_color", colour);
        }
        Look::Trident(glint, stuck) => {
            m.boolean("in_ground", stuck).boolean("foil", glint);
        }
        _ if !fresh => {}
        Look::Plain => {}
        Look::Blue => {
            m.boolean("dangerous", true);
        }
        Look::Item(name, meta) => item(m, "item_stack", name, meta, None),
        Look::Rocket(tag, angle) => {
            // 星は、弾ける合図（ENTITY_EVENT 17）の時にクライアントがこの物から描く
            if let Some(t) = tag {
                item(m, "fireworks_item", "minecraft:firework_rocket", 0, Some(t.clone()));
            }
            m.boolean("shot_at_angle", angle);
        }
        // 残りはクライアントが自分で数える（ふくらむのは終わりの 10 tick）
        Look::Tnt(fuse) => {
            m.int("fuse", fuse as i32);
        }
    }
}

fn rot(v: [f32; 3]) -> (f32, f32) {
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    if h < 1e-6 && v[1].abs() < 1e-6 {
        return (0.0, 0.0);
    }
    (v[0].atan2(v[2]).to_degrees(), v[1].atan2(h).to_degrees())
}

/// その次元の飛ぶ物（遠さは呼ぶ側で見る）
pub(crate) fn list(m: &Mobs, dim: i32) -> Vec<Shot<'_>> {
    let mut v = vec![];
    for a in m.arrows.values() {
        if a.dim != dim {
            continue;
        }
        // 統合版と同じ向き（arrow_rot: BDS の矢の決まり = Java の飛ぶ物と同じ。止まったら最後の向き）
        let [p, y] = crate::game::mobs::arrows::arrow_rot(a);
        v.push(Shot { rid: a.rid, name: crate::game::mobs::arrows::java_type(a), pos: a.pos, yaw: y, pitch: p, data: a.owner as i32, block: None, look: arrow_look(a) });
    }
    for t in m.thrown.values() {
        if t.dim != dim {
            continue;
        }
        let (yaw, pitch) = rot(t.vel);
        v.push(Shot { rid: t.rid, name: t.kind.entity(), pos: t.pos, yaw, pitch, data: 0, block: None, look: thrown_look(t.kind) });
    }
    for r in m.rockets.values().filter(|r| r.dim == dim) {
        let (yaw, pitch) = rot(r.vel);
        v.push(Shot { rid: r.rid, name: "minecraft:fireworks_rocket", pos: r.pos, yaw, pitch, data: 0, block: None, look: Look::Rocket(r.tag.as_ref(), r.angled()) });
    }
    for t in m.tnt.values() {
        if t.dim != dim {
            continue;
        }
        v.push(Shot { rid: t.rid, name: "minecraft:tnt", pos: t.pos, yaw: 0.0, pitch: 0.0, data: 0, block: None, look: Look::Tnt(t.fuse) });
    }
    // 投げたエンダーアイ（game/mobs/eye.rs）。前はこの一覧に無く、Java の人には音だけで、飛ぶ向きが見えなかった
    for e in m.eyes.iter().filter(|e| e.dim == dim) {
        v.push(Shot { rid: e.rid, name: crate::game::mobs::eye::EYE_ID, pos: e.pos, yaw: 0.0, pitch: 0.0, data: 0, block: None, look: Look::Plain });
    }
    // エヴォーカーの牙（game/mobs/evoker.rs）。Java の向きは、並ぶ方向そのもの（EvokerFangs。統合版は 90 度ずれている）。
    // 噛む合図（ENTITY_EVENT 4。ents.rs の observe）が来るまで、クライアントは描かない。12/25 まではどれも見えなかった
    for (rid, pos, yaw, _) in m.magic.shown().filter(|f| f.3 == dim) {
        v.push(Shot { rid, name: crate::game::mobs::evoker::FANG, pos, yaw: yaw + 90.0, pitch: 0.0, data: 0, block: None, look: Look::Plain });
    }
    // 落ちるブロック（砂・砂利・鍾乳石など。game/mobs/falling.rs）
    for f in m.falling.values() {
        if f.dim != dim {
            continue;
        }
        v.push(Shot { rid: f.rid, name: "minecraft:falling_block", pos: f.pos, yaw: 0.0, pitch: 0.0, data: 0, block: Some(f.block), look: Look::Plain });
    }
    v
}

#[cfg(test)]
mod look_tests {
    use super::*;

    #[test]
    fn values_of_flying_things() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let data = JavaData::load(&sh.blocks);
        let of = |name: &str, look: Look, fresh: bool| {
            let mut m = Meta::new(&data.entities[data.entity_of(name).unwrap() as usize]);
            put(&mut m, &data, &sh, look, fresh);
            m.bytes().to_vec()
        };
        // 矢: flags（8・BYTE）・in_ground（10・BOOL）・effect_color（11・INT）
        assert_eq!(of("minecraft:arrow", Look::Arrow(true, 5, false), false), [8, 0, 1, 10, 8, 0, 11, 1, 5]);
        assert_eq!(of("minecraft:arrow", Look::Arrow(true, 5, true), false), [8, 0, 0, 10, 8, 1, 11, 1, 5]);
        assert_eq!(of("minecraft:thrown_trident", Look::Trident(true, false), false), [10, 8, 0, 12, 8, 1]);
        assert_eq!(of("minecraft:wither_skull", Look::Blue, true), [8, 8, 1]);
        assert_eq!(of("minecraft:tnt", Look::Tnt(12), true), [8, 1, 12]);
        assert!(of("minecraft:tnt", Look::Tnt(12), false).is_empty());
        // 投げた物: item_stack（8・ITEM）・数 1・物の番号・足す部品の数・消す部品 0
        let brown = of("minecraft:egg", Look::Item("minecraft:brown_egg", 0), true);
        assert_eq!(brown[..3], [8, 7, 1]);
        assert_ne!(brown, of("minecraft:egg", Look::Item("minecraft:blue_egg", 0), true));
        // ポーションは中身（色）が番号ごとに違う。残留は残留の瓶のエンティティで見せる
        let heal = of("minecraft:splash_potion", Look::Item("minecraft:splash_potion", 21), true);
        assert_ne!(heal, of("minecraft:splash_potion", Look::Item("minecraft:splash_potion", 25), true));
        for n in ["minecraft:lingering_potion", "minecraft:trader_llama"] {
            assert_eq!(data.entities[data.entity_of(n).unwrap() as usize].name, n);
        }
        // 花火: fireworks_item（8・ITEM）のあとに shot_at_angle（10・BOOL）
        let r = of("minecraft:fireworks_rocket", Look::Rocket(None, true), true);
        assert_eq!(r, [10, 8, 1]);
    }
}
