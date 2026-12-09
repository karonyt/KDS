//! 飛ぶ物（矢・トライデント・火の玉・投げた物・花火・TNT）を Java の人に見せる（釣りの浮きは ents.rs）。ents.rs の sync がこの一覧を見えるものに足す。
//! 動かすのは統合版と同じ処理（game/mobs/arrows.rs・thrown.rs・fishing.rs・firework.rs・tnt.rs）。ここは見えるものの一覧を作るだけ。
//! - 種類は統合版の名前から（entities.tsv: thrown_trident → trident・fishing_hook → fishing_bobber など）。
//! - ADD_ENTITY の data: 矢・トライデント・火の玉は撃った人のエンティティ番号。
//! - 向き: Java の飛ぶ物は yRot = atan2(vx, vz)・xRot = atan2(vy, 水平)（Projectile.shoot と同じ。人の向きとは符号が逆。BDS の矢も同じ）。
use crate::game::mobs::Mobs;

pub(crate) struct Shot {
    pub rid: u64,
    pub name: &'static str,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub data: i32,
    /// 落ちるブロック: 統合版のブロックの番号（ADD_ENTITY の data は Java のブロックの状態の番号。ents.rs が直す）
    pub block: Option<u32>,
}

fn rot(v: [f32; 3]) -> (f32, f32) {
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    if h < 1e-6 && v[1].abs() < 1e-6 {
        return (0.0, 0.0);
    }
    (v[0].atan2(v[2]).to_degrees(), v[1].atan2(h).to_degrees())
}

/// その次元の飛ぶ物（遠さは呼ぶ側で見る）
pub(crate) fn list(m: &Mobs, dim: i32) -> Vec<Shot> {
    let mut v = vec![];
    for a in m.arrows.values() {
        if a.dim != dim {
            continue;
        }
        // 統合版と同じ向き（arrow_rot: BDS の矢の決まり = Java の飛ぶ物と同じ。止まったら最後の向き）
        let [p, y] = crate::game::mobs::arrows::arrow_rot(a);
        v.push(Shot { rid: a.rid, name: crate::game::mobs::arrows::java_type(a), pos: a.pos, yaw: y, pitch: p, data: a.owner as i32, block: None });
    }
    for t in m.thrown.values() {
        if t.dim != dim {
            continue;
        }
        let (yaw, pitch) = rot(t.vel);
        v.push(Shot { rid: t.rid, name: t.kind.entity(), pos: t.pos, yaw, pitch, data: 0, block: None });
    }
    // 花火は次元を持たない（オーバーワールドで見せる）
    if dim == 0 {
        for r in m.rockets.values() {
            let (yaw, pitch) = rot(r.vel);
            v.push(Shot { rid: r.rid, name: "minecraft:fireworks_rocket", pos: r.pos, yaw, pitch, data: 0, block: None });
        }
    }
    for t in m.tnt.values() {
        if t.dim != dim {
            continue;
        }
        v.push(Shot { rid: t.rid, name: "minecraft:tnt", pos: t.pos, yaw: 0.0, pitch: 0.0, data: 0, block: None });
    }
    // 落ちるブロック（砂・砂利・鍾乳石など。game/mobs/falling.rs）
    for f in m.falling.values() {
        if f.dim != dim {
            continue;
        }
        v.push(Shot { rid: f.rid, name: "minecraft:falling_block", pos: f.pos, yaw: 0.0, pitch: 0.0, data: 0, block: Some(f.block) });
    }
    v
}
