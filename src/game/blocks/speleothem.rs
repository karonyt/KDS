//! 鍾乳石（pointed_dripstone）とつらら（icicle。1.26.70）: 置く向きと太さ・支え・落下・とがった先への落下。
//!
//! 決まりは Java 26.4 の SpeleothemBlock（calculateTipDirection・calculateSpeleothemThickness・isValidSpeleothemPlacement・
//! spawnFallingStalactite）。BDS 1.26.70.3 で見たもの（12/9）:
//! - setblock で縦に 3 つ下げると太さは上から base・frustum・tip に直る。既定の状態は hanging=true。
//! - 支えを消すと、下がっている物は 1 つずつ falling_block になって落ち、着地で LevelEvent 2021（かけら）と 1064（音）、
//!   1 つずつアイテムになる（つららも落とす）。
//!
//! 落ちるのは mobs/falling.rs のエンティティ（1 つずつ）。先だけが当たる（⌈落ちた高さ − 1⌉ × 6、上限 40。
//! Java の setHurtsEntities(size は最低 6, 40)）。着地の場所にアイテムと音（ticking/fall.rs の land_all）。
//! 投げたトライデント（速さ > 0.6）が当たると壊れる（mod.rs の speleothem_hit・mobs/arrows.rs。Java の onProjectileHit から。BDS では未確認）。
use super::*;

pub fn is(n: &str) -> bool {
    // 硫黄のとげ（sulfur_spike）も同じ状態を持ち、同じ置き方（BDS 1.26.70.3: 床の上に置くと hanging=0）
    matches!(n, "pointed_dripstone" | "icicle" | "sulfur_spike")
}

fn hanging(c: &Ctx, rid: u32) -> bool {
    c.i(rid, "hanging") == Some(1)
}

/// 同じ種類で同じ向きの物か
fn same_dir(c: &Ctx, rid: u32, name: &str, hang: bool) -> bool {
    c.name(rid) == name && hanging(c, rid) == hang
}

/// その向きで置けるか（根元の側が固い面か、同じ向きの同じ物）
pub fn valid(c: &Ctx, p: [i32; 3], name: &str, hang: bool) -> bool {
    let behind = side(p, if hang { 1 } else { 0 });
    c.solid(behind, if hang { 0 } else { 1 }) || same_dir(c, c.get(behind), name, hang)
}

pub fn can_stay(c: &Ctx, p: [i32; 3], rid: u32) -> bool {
    valid(c, p, c.name(rid), hanging(c, rid))
}

/// 太さ（先の側と根元の側の隣で決まる）
fn thickness(c: &Ctx, p: [i32; 3], name: &str, hang: bool, merge: bool) -> &'static str {
    let front = c.get(side(p, if hang { 0 } else { 1 }));
    if same_dir(c, front, name, !hang) {
        return if merge || c.s(front, "dripstone_thickness") == Some("merge") { "merge" } else { "tip" };
    }
    if !same_dir(c, front, name, hang) {
        return "tip";
    }
    if matches!(c.s(front, "dripstone_thickness"), Some("tip") | Some("merge")) {
        return "frustum";
    }
    let behind = c.get(side(p, if hang { 1 } else { 0 }));
    if !same_dir(c, behind, name, hang) {
        return "base";
    }
    "middle"
}

/// 置くときの状態。face は置いた面（0 = 下面に当てた → 下げる）。どちらの向きでも置けなければ None。
/// 向かい合う先はつなげる（merge。しゃがんでいればつなげない）
pub fn placed(c: &Ctx, p: [i32; 3], rid: u32, face: u8, sneaking: bool) -> Option<u32> {
    let name = c.name(rid).to_string();
    let want = face == 0;
    let hang = if valid(c, p, &name, want) {
        want
    } else if valid(c, p, &name, !want) {
        !want
    } else {
        return None;
    };
    let th = thickness(c, p, &name, hang, !sneaking);
    let mut st: Vec<(&str, V)> = vec![("hanging", V::B(hang)), ("dripstone_thickness", V::S(th))];
    if state::has(&c.shared.blocks, rid, "attached_bit") {
        // つらら: 根元（固いブロックに付いている）
        let behind = c.get(side(p, if hang { 1 } else { 0 }));
        st.push(("attached_bit", V::B(!same_dir(c, behind, &name, hang))));
    }
    Some(c.set(rid, &st))
}

/// 隣が変わったときの形（太さ）
pub fn derive(c: &Ctx, p: [i32; 3], rid: u32) -> u32 {
    let hang = hanging(c, rid);
    let merge = c.s(rid, "dripstone_thickness") == Some("merge");
    let th = thickness(c, p, c.name(rid), hang, merge);
    c.set(rid, &[("dripstone_thickness", V::S(th))])
}

/// とがった先（上向きの tip）か: 上に落ちると痛い
pub fn is_spike(blocks: &crate::data::Blocks, rid: u32) -> bool {
    is(state::short(blocks, rid)) && state::get_i(blocks, rid, "hanging") != Some(1) && state::get_s(blocks, rid, "dripstone_thickness") == Some("tip")
}

/// 支えを失った下がっている物（q から下の同じ向きの列）を落とす。処理したら true。
#[allow(clippy::too_many_arguments)]
pub(super) fn fall(c: &Ctx, bw: &mut BlockWorld, sessions: &mut HashMap<ConnId, Session>, q: [i32; 3], out: &mut Outbox, ents: &mut Entities, rng: &mut Rng, depth: u32) -> bool {
    let s = c.shared;
    let r0 = c.get(q);
    let name = c.name(r0).to_string();
    if !is(&name) || !hanging(c, r0) {
        return false;
    }
    // 列（上から下へ。先まで）
    let mut col: Vec<([i32; 3], u32)> = vec![];
    let mut p = q;
    loop {
        let r = c.get(p);
        if !same_dir(c, r, &name, true) {
            break;
        }
        col.push((p, r));
        if matches!(c.s(r, "dripstone_thickness"), Some("tip") | Some("merge")) {
            break;
        }
        p = side(p, 0);
    }
    let Some(&(tip, tip_rid)) = col.last() else { return false };
    // 上から 1 つずつ落ちるエンティティにする（mobs/falling.rs）。当たるのは先だけ:
    // ⌈落ちた高さ − 1⌉ × 6、上限 40（Java の setHurtsEntities。大きさは最低 6）
    let hurt = crate::game::mobs::falling::Hurt { per: 6.0, max: 40.0, key: "death.attack.stalactite", cause: "stalactite" };
    for &(p, r) in &col {
        put(c, sessions, out, p, s.air);
        // 落ちている間の見た目と、落とすアイテム・かけらは先の形（BDS も、どの段も先の形の番号で来る）
        crate::game::mobs::falling::spawn(&mut ents.mobs, s, sessions, out, p, tip_rid, (p == tip).then_some(hurt), true);
        let _ = r;
    }
    let _ = &rng;
    for &(p, _) in &col {
        update_around(c, bw, sessions, p, out, ents, rng, depth + 1);
    }
    true
}
