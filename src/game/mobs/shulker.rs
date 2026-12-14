//! シュルカー（BDS 1.26.70.3 と突き合わせた。12/14 tools/use-cmp/shulker.py・記録は shulker.rs の下のテスト）。
//!
//! 測ったこと（gt-join-2670 で BDS 1.26.70.3 に summon して見た）:
//! - くっつく: 入ったマスの 6 方向（下・上・北・南・西・東の順）の隣が「くっつけるブロック」の面ならそこに付く。
//!   付ける面が無い（ホッパー・ガラス・葉・ハーフ・階段・チェスト・グロウストーン・氷・TNT・足場…の上に出した）と、すぐ
//!   テレポートする。くっつけるかは「6 面とも固い」かつ BDS で付かなかった表（shulker_table.rs）に無いこと。
//! - metadata: 64 Peek（閉 0・ときどき覗く 30・狙う 100）・65 AttachFace（くっつく向き 0〜5）・66 Attached 1・67 AttachedPos。
//!   覗くのは Java の ShulkerPeekGoal と同じく相手がいない時 1/40 で 30、20〜60 tick で閉じる。開く・閉じる音 shulker.open/close。
//! - テレポート: 今の所から ±8 の空気のマスで、くっつける面のある所（5 回試す）。音 teleport は元の所。
//!   体力が半分を切る傷で 1/4（Java の Shulker.hurt）・付ける面が無くなった時。
//! - 弾がシュルカーに当たる: 傷 4 と浮遊。開いていればテレポートし、元の所に同じ色のシュルカーが出る（複製）。
//!   近く（±8 の箱）のシュルカーの数 n で (n-1)/5 の確率で出ない（Java の hitByShulkerBullet）。BDS で 2 体並べると
//!   25 秒で 5 体増え、出た所はどれも弾が当たったシュルカーの元の所だった。
//! - BDS は当たりの大きさを 0.6 × 1.8 と送る（metadata 53/54）。弾の当たりもこの箱（BDS で上を通る弾が当たって増えた）。
//!   目の高さだけは足元 + 0.5（mod.rs の eye。天井のある罠で人が見えるように）。
use super::*;

pub const ID: &str = "minecraft:shulker";

const DIRS: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

pub fn is(m: &Mob) -> bool {
    m.def().id == ID
}

/// シュルカーごとの状態（Ai の x.shk）
#[derive(Default, Clone)]
pub struct State {
    /// くっついているマス（None = まだ決めていない）
    pub at: Option<[i32; 3]>,
    pub face: u8,
    pub peek: u8,
    pub peek_until: u64,
    /// 半分を切る傷を受けた（次の tick に 1/4 でテレポート）
    pub hurt_tp: bool,
    /// 弾が当たった（次の tick に複製を試す）
    pub bullet: bool,
    /// 付ける面が無くてテレポートに失敗した: 次に試す age
    pub retry: u64,
}

/// そのブロックの面にくっつけるか（BDS 1.26.70.3 で試した: 丸ごとの固いブロックのうち、下の表の物は付かない）
pub fn attachable(sh: &Shared, rid: u32) -> bool {
    if rid == sh.air {
        return false;
    }
    let Some(b) = sh.tables.blocks.get(&rid) else { return false };
    if !b.solid.iter().all(|x| *x) {
        return false;
    }
    !not_attachable(crate::game::blocks::state::short(&sh.blocks, rid))
}

/// 6 面とも固いが、BDS がくっつかないブロック（名前は minecraft: を除いたもの）
fn not_attachable(n: &str) -> bool {
    n.ends_with("glass") || NOT_ATTACH.binary_search(&n).is_ok()
}

include!("shulker_table.rs");

fn free(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> bool {
    crate::world::terrain_gen::y_in(p[1]) && t.block(sh, p) == sh.air
}

/// p のマスで付ける向き（最初に見つかったもの）
fn find_face(t: &mut Terrain, sh: &Shared, p: [i32; 3]) -> Option<u8> {
    (0..6).find(|&i| {
        let d = DIRS[i];
        let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        let r = t.block(sh, q);
        attachable(sh, r)
    }).map(|i| i as u8)
}

fn can_stay(t: &mut Terrain, sh: &Shared, p: [i32; 3], face: u8) -> bool {
    let d = DIRS[face as usize];
    let r = t.block(sh, [p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
    attachable(sh, r)
}

/// ±8 のどこかへ（Java の teleportSomewhere: 5 回）
fn teleport(mb: &mut Mob, t: &mut Terrain, sh: &Shared, rng: &mut Rng, out: &mut Outbox) -> bool {
    let Some(at) = mb.ai.x.shk.at else { return false };
    for _ in 0..5 {
        let p = [at[0] + rng.range(-8, 8), at[1] + rng.range(-8, 8), at[2] + rng.range(-8, 8)];
        if !free(t, sh, p) {
            continue;
        }
        let Some(face) = find_face(t, sh, p) else { continue };
        send_to(out, &mb.viewers, &mob_sound("teleport", mb.pos, ID));
        set_at(mb, p, face);
        mb.ai.x.shk.peek = 0;
        mb.ai.target = None;
        mb.meta_dirty = true;
        return true;
    }
    false
}

fn set_at(mb: &mut Mob, p: [i32; 3], face: u8) {
    mb.ai.x.shk.at = Some(p);
    mb.ai.x.shk.face = face;
    mb.pos = [p[0] as f32 + 0.5, p[1] as f32, p[2] as f32 + 0.5];
    mb.vel = [0.0; 3];
    mb.meta_dirty = true;
}

/// 傷を受けた後（mod.rs の hurt_inner から）
pub fn hurt(mb: &mut Mob, bullet: bool) {
    if mb.health > 0.0 && mb.health < mb.max_hp() * 0.5 {
        mb.ai.x.shk.hurt_tp = true;
    }
    if bullet {
        mb.ai.x.shk.bullet = true;
    }
}

/// 閉じていると矢は弾かれる（Java の Shulker.hurt。弾・殴る・爆発は通る）
pub fn deflects(mb: &Mob, cause: &str, arrow: bool) -> bool {
    mb.ai.x.shk.peek == 0 && cause == "projectile" && arrow
}

/// 毎 tick（mod.rs の tick から。考え（ai.rs）の後）
pub fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox, rng: &mut Rng) {
    let rids: Vec<u64> = m.list.iter().filter(|(_, x)| x.dead.is_none() && x.def().id == ID).map(|(r, _)| *r).collect();
    if rids.is_empty() {
        return;
    }
    let mut dupes: Vec<([i32; 3], i32, i32, i32, u64)> = vec![];
    for rid in rids {
        let Some(mb) = m.list.get_mut(&rid) else { continue };
        let dim = mb.dim;
        let t = if dim == 0 { &mut m.terrain } else { &mut m.terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
        let age = mb.age;
        // くっつくマスを決める・動かない（浮遊・吹き飛びでずれても戻す）
        let at = match mb.ai.x.shk.at {
            Some(a) => a,
            None => {
                let p = [mb.pos[0].floor() as i32, mb.pos[1].round() as i32, mb.pos[2].floor() as i32];
                let face = find_face(t, shared, p).unwrap_or(0);
                set_at(mb, p, face);
                p
            }
        };
        let want = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
        if mb.pos != want {
            mb.pos = want;
        }
        mb.vel = [0.0; 3];
        // 傷でテレポート（1/4）・弾で複製
        let mut moved = false;
        if std::mem::take(&mut mb.ai.x.shk.hurt_tp) && rng.below(4) == 0 {
            moved = teleport(mb, t, shared, rng, out);
            mb.ai.x.shk.bullet = false;
        }
        if std::mem::take(&mut mb.ai.x.shk.bullet) && !moved && mb.ai.x.shk.peek > 0 && teleport(mb, t, shared, rng, out) {
            dupes.push((at, mb.variant, mb.color, dim, rid));
            moved = true;
        }
        // 付ける面が無くなった: ほかの面・無ければテレポート
        if !moved && !can_stay(t, shared, at, mb.ai.x.shk.face) {
            if let Some(f) = find_face(t, shared, at) {
                mb.ai.x.shk.face = f;
                mb.meta_dirty = true;
            } else if age >= mb.ai.x.shk.retry && !teleport(mb, t, shared, rng, out) {
                mb.ai.x.shk.retry = age + 20;
            }
        }
        // 覗く（Peek）
        let old = mb.ai.x.shk.peek;
        let peek = if mb.ai.target.is_some() {
            100
        } else if old == 100 {
            0
        } else if old > 0 {
            if age >= mb.ai.x.shk.peek_until { 0 } else { old }
        } else if rng.below(40) == 0 {
            mb.ai.x.shk.peek_until = age + 20 * (1 + rng.below(3) as u64);
            30
        } else {
            0
        };
        if peek != old {
            mb.ai.x.shk.peek = peek;
            mb.meta_dirty = true;
            if (old == 0) != (peek == 0) {
                send_to(out, &mb.viewers, &mob_sound(if peek > 0 { "shulker.open" } else { "shulker.close" }, mb.pos, ID));
            }
        }
    }
    // 複製: 元の所に同じ色。±8 の箱のシュルカーの数で (n-1)/5 の確率で出ない
    for (at, variant, color, dim, from) in dupes {
        let c = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
        let n = m.list.values().filter(|x| x.dead.is_none() && x.dim == dim && x.def().id == ID && (0..3).all(|i| (x.pos[i] - c[i]).abs() <= 8.5)).count();
        let f = (n as f32 - 1.0) / 5.0;
        if rng.f32() < f {
            continue;
        }
        let Some(def) = tables().find(ID) else { continue };
        let _ = from;
        let r = m.spawn(shared, def, c, 0.0, true);
        if let Some(nb) = m.list.get_mut(&r) {
            nb.dim = dim;
            nb.variant = variant;
            nb.color = color;
            nb.ai.x.shk.at = None;
        }
    }
}

/// metadata の数と中身（mod.rs の write_meta）
pub fn meta_count(m: &Mob) -> u32 {
    if is(m) { 4 } else { 0 }
}

pub fn write_meta(m: &Mob, w: &mut Writer) {
    if !is(m) {
        return;
    }
    let s = &m.ai.x.shk;
    let at = s.at.unwrap_or([m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32]);
    // 鍵・型・型（26.70 は型を 2 回書く。mod.rs の write_meta の ty と同じ）
    w.varu32(64).varu32(0).u8(0).u8(s.peek);
    w.varu32(65).varu32(0).u8(0).u8(s.face);
    w.varu32(66).varu32(0).u8(0).u8(1);
    w.varu32(67).varu32(6).u8(6).vari32(at[0]).vari32(at[1]).vari32(at[2]);
}

#[cfg(test)]
mod tests {
    #[test]
    fn table_sorted() {
        let mut v = super::NOT_ATTACH.to_vec();
        v.sort();
        assert_eq!(v, super::NOT_ATTACH);
        assert!(super::not_attachable("tinted_glass") && super::not_attachable("hard_red_stained_glass") && !super::not_attachable("stone"));
    }
}
