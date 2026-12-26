//! シュルカー（BDS 1.26.70.3 と突き合わせた。12/14 tools/use-cmp/shulker.py・記録は shulker.rs の下のテスト）。
//!
//! 測ったこと（gt-join-2670 で BDS 1.26.70.3 に summon して見た）:
//! - くっつく: 入ったマスの 6 方向（下・上・北・南・西・東の順）の隣が「くっつけるブロック」の面ならそこに付く。
//!   付ける面が無い（ホッパー・ガラス・葉・ハーフ・階段・チェスト・グロウストーン・氷・TNT・足場…の上に出した）と、すぐ
//!   テレポートする。くっつけるかは「6 面とも固い」かつ BDS で付かなかった表（shulker_table.rs）に無いこと。
//! - metadata: 64 Peek（閉 0・ときどき覗く 30・狙う 100）・65 AttachFace（くっつく向き 0〜5）・66 Attached 1・67 AttachedPos。
//!   覗くのは Java の ShulkerPeekGoal と同じく相手がいない時 1/40 で 30、20〜60 tick で閉じる。開く・閉じる音 shulker.open/close。
//! - テレポート: 今の所から ±8 の空気のマスで、くっつける面のある所（5 回試す）。音 teleport は元の所。
//!   その面から開いたときの箱（自分のマス＋面の反対側の 1 マス）が空気でほかのシュルカーがいないこと
//!   （Java の Shulker.canStayAt の getProgressAabb）。12/18 #1568「ガラスの中・ボタンの上へテレポートする」は
//!   これが無く、開けない 1 マスの隙間にも行っていた。BDS 1.26.70.3 で測った（tools/use-cmp/shulkertp）:
//!   石の箱に 1 マスの穴 40 と縦 2 マスの穴 4 を作って付く面を外すと、20 回のうち行った 8 回はどれも縦 2 マスの穴だった。
//!   移り先のマス・開く 1 マスとも空気（minecraft:air）だけ。ボタン・感圧板・松明・カーペット・雪・草なども不可（12/18 運営の指示）。
//!   付ける面が無くなったら、行けるまで毎 tick 試す（4 秒で半分ほどが動いた。前は 20 tick おき）。
//!   今いる所に留まるのは、面があって開く側がふさがれていない間（can_stay。ガラスなら留まる）。自分のマスに置かれても移る（fills_own）。
//!   体力が半分を切る傷で 1/4（Java の Shulker.hurt）・付ける面が無くなった時。
//! - 弾がシュルカーに当たる: 傷 4 と浮遊。開いていればテレポートし、元の所に同じ色のシュルカーが出る（複製）。
//!   近く（±4.5）のほかのシュルカーの数で出ない割合が決まる（crowded）。BDS で 2 体並べると
//!   25 秒で 5 体増え、出た所はどれも弾が当たったシュルカーの元の所だった。とどめの弾なら移り先が無くても出る
//!   （12/26 bp/KaroDuel2: 装置の形で 132 回とも出た）。閉じていると弾の傷は 0・防具 20 は閉じている時だけ。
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
    /// 今の開き具合（0〜1）。peek（目当て）へ 1 tick 0.05 ずつ寄る（当たりの箱の大きさ。proj_box）
    pub cur: f32,
    /// マスを決めたばかりで、付ける面をまだ見ていない（place）
    pub fresh: bool,
    /// 決めたときの高さが 0.3〜0.5 の端数だった（古い保存。tick）
    pub low: bool,
}

/// 開き具合 → 箱が面の反対側へ伸びる長さ（Java の Shulker.getPhysicalPeek: 0.5 − sin((0.5 + p)π) × 0.5）。
/// BDS 1.26.70.3 で測った（12/18 #1545 shulkerproj-run b2）: 覗き 30 の壁のシュルカーにトライデントが z 1.206（= 1 + 0.206）、
/// 開き始めて 2 tick（0.1）の矢が z 1.024（= 1 + 0.0245）、狙って開いた（100）シュルカーに z 1.9999 で当たった
pub fn physical_peek(p: f32) -> f32 {
    0.5 - (std::f32::consts::PI * (0.5 + p)).sin() * 0.5
}

/// 矢・トライデントが当たる箱（ワールドの座標 [x0, y0, z0, x1, y1, z1]）: くっついたマスの 1 × 1 × 1 と、開いた分だけ
/// 面の反対側へ伸ばした所（Java の Shulker.makeBoundingBox / getProgressAabb）。BDS 1.26.70.3 で測った（12/18 #1545）:
/// 天井のシュルカー（閉）の横の面 z 1.0 に矢が当たり、開いたシュルカーには下のマス（y 153.38）でトライデントが当たる。
/// metadata の大きさ 0.6 × 1.8（足元から上へ 1.8）は当たりには使われない。前は 0.6 × 1.8 で見ていて、天井のシュルカーでは
/// 箱が天井のブロックの中まで伸び、そこで当たったトライデントがブロックの中から刺さって宙（天井）に止まり、拾えなかった
pub fn proj_box(m: &Mob) -> [f32; 6] {
    let s = &m.ai.x.shk;
    let at = s.at.unwrap_or([m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32]);
    let mut b = [at[0] as f32, at[1] as f32, at[2] as f32, at[0] as f32 + 1.0, at[1] as f32 + 1.0, at[2] as f32 + 1.0];
    let e = physical_peek(s.cur.clamp(0.0, 1.0));
    let d = DIRS[(s.face as usize).min(5)];
    for i in 0..3 {
        // 面のある向き d の反対へ伸びる
        if d[i] > 0 {
            b[i] -= e;
        } else if d[i] < 0 {
            b[i + 3] += e;
        }
    }
    b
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

/// テレポート先で付ける向き: 面があり、開いたときの箱（面の反対側の 1 マス）が空気で、シュルカーもいない
/// （Java の Shulker.findAttachableSurface → canStayAt）
fn find_face_open(t: &mut Terrain, sh: &Shared, p: [i32; 3], taken: &[[i32; 3]]) -> Option<u8> {
    (0..6).find(|&i| {
        let d = DIRS[i];
        if !attachable(sh, t.block(sh, [p[0] + d[0], p[1] + d[1], p[2] + d[2]])) {
            return false;
        }
        let f = [p[0] - d[0], p[1] - d[1], p[2] - d[2]];
        !taken.contains(&f) && room(t, sh, f)
    }).map(|i| i as u8)
}

/// 開くための 1 マス f も空気だけ（12/18 運営: 移り先・開く 1 マスとも minecraft:air のみ。ボタン・感圧板・松明・カーペット・雪・草なども不可）
fn room(t: &mut Terrain, sh: &Shared, f: [i32; 3]) -> bool {
    free(t, sh, f)
}

/// 今いるマスに留まれるか: 付く面があり、開く側（面の反対の 1 マス）が「くっつけるブロック」でふさがれていない。
/// BDS 1.26.70.3（12/26 bp/KaroShk4 の cube、700 種）: 開く側に置いて移った物は、くっつく物の一覧と同じ（ガラス・階段・水などでは留まる）
fn can_stay(t: &mut Terrain, sh: &Shared, p: [i32; 3], face: u8) -> bool {
    let d = DIRS[face as usize];
    let r = t.block(sh, [p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
    attachable(sh, r) && !fills(sh, t.block(sh, [p[0] - d[0], p[1] - d[1], p[2] - d[2]]))
}

/// 開く側をふさぐブロック。落ちる物（砂など）はその場に残らないので見ない（BDS でも移らなかった）
fn fills(sh: &Shared, rid: u32) -> bool {
    attachable(sh, rid) && !falls(crate::game::blocks::state::short(&sh.blocks, rid))
}

fn falls(n: &str) -> bool {
    matches!(n, "sand" | "red_sand" | "gravel" | "anvil" | "chipped_anvil" | "damaged_anvil" | "dragon_egg") || n.ends_with("concrete_powder")
}

/// 自分のマスに置かれると移るブロック（同じ測り）: くっつく物から OWN_STAY を除き、水・溶岩・光る物・TNT を足した物
fn fills_own(sh: &Shared, rid: u32) -> bool {
    if rid == sh.air {
        return false;
    }
    let n = crate::game::blocks::state::short(&sh.blocks, rid);
    matches!(n, "water" | "flowing_water" | "lava" | "flowing_lava" | "beacon" | "glowstone" | "sea_lantern" | "tnt") || (fills(sh, rid) && !own_stay(n))
}

fn own_stay(n: &str) -> bool {
    n.ends_with("copper_grate")
        || matches!(n, "chorus_flower" | "compound_creator" | "farmland" | "grass_path" | "invisible_bedrock" | "lab_table" | "mangrove_roots" | "material_reducer" | "piston" | "sticky_piston")
}

/// ±8 のどこかへ（Java の teleportSomewhere: 5 回）
fn teleport(mb: &mut Mob, t: &mut Terrain, sh: &Shared, taken: &[[i32; 3]], rng: &mut Rng, out: &mut Outbox) -> bool {
    let Some(at) = mb.ai.x.shk.at else { return false };
    for _ in 0..5 {
        let p = [at[0] + rng.range(-8, 8), at[1] + rng.range(-8, 8), at[2] + rng.range(-8, 8)];
        if !free(t, sh, p) || taken.contains(&p) {
            continue;
        }
        let Some(face) = find_face_open(t, sh, p, taken) else { continue };
        send_to(out, &mb.viewers, &said(mb, "teleport", mb.pos));
        set_at(mb, p, face);
        mb.ai.x.shk.peek = 0;
        mb.ai.x.shk.cur = 0.0;
        mb.ai.target = None;
        mb.meta_dirty = true;
        return true;
    }
    false
}

/// 付くマスを今の位置から決める（面は次の tick で見る）。体の動きの処理より先に呼ぶ: 天井のブロックに体の箱がかかって押し下げられ、
/// 1 段下のマスに付いてしまう（12/26 bp/KaroRst1: 79 へ tp すると 78 に付き、付く面が無くて別の所へ移った）
pub fn place(mb: &mut Mob) {
    let s = &mut mb.ai.x.shk;
    s.at = Some([mb.pos[0].floor() as i32, mb.pos[1].round() as i32, mb.pos[2].floor() as i32]);
    s.fresh = true;
    s.low = (0.3..0.5).contains(&(mb.pos[1] - mb.pos[1].floor()));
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

/// 複製で仲間を数える範囲（中心どうし。BDS 1.26.70.3 12/26 bp/KaroDup11: 6 体を 4 マス離すと 15 回とも出ず、5 マスなら 28 回とも出た。
/// 前は Java の ±8 で、離れた 1 体のせいで出直せないことがあった #1545）
const CROWD: f32 = 4.5;

/// 仲間の数ごとの、複製が出ない割合。BDS 1.26.70.3 で数えた（12/26 bp/KaroDup4・7・11。Java の (n-1)/5 より低い）:
/// 0〜1 体 0/200 以上・2 体 23/207・3 体 19/94・4 体 56/111・6 体 38/38。5 体は測っていないので間を取った
fn crowded(n: usize) -> f32 {
    match n {
        0 | 1 => 0.0,
        2 => 0.11,
        3 => 0.2,
        4 => 0.5,
        5 => 0.75,
        _ => 1.0,
    }
}

/// 閉じている（覗いてもいない）
pub fn shut(mb: &Mob) -> bool {
    mb.ai.x.shk.peek == 0
}

/// 閉じていると矢は弾かれる（Java の Shulker.hurt。弾・殴る・爆発は通る）
pub fn deflects(mb: &Mob, cause: &str, arrow: bool) -> bool {
    mb.ai.x.shk.peek == 0 && cause == "projectile" && arrow
}

/// 毎 tick（mod.rs の tick から。考え（ai.rs）の後）
pub fn tick(m: &mut Mobs, shared: &Shared, out: &mut Outbox, rng: &mut Rng) {
    let rids: Vec<u64> = m.list.iter().filter(|(_, x)| x.dead.is_none() && x.def().id == ID).map(|(r, _)| *r).collect();
    let mut dupes: Vec<([i32; 3], [f32; 3], i32, i32, i32, u64)> = vec![];
    // とどめの弾: 移り先が無くても、倒れた所に同じ色の 1 体が出る（BDS 1.26.70.3 12/26 bp/KaroDuel1: 72 回とも元のマスに体力 30 で出た。
    // Java の teleportSomewhere が「生きていなければ true」を返すのと同じ）。前は倒れた物を見ておらず、仲間の弾で減る一方だった（#1545）
    for (rid, x) in m.list.iter_mut().filter(|(_, x)| x.dead.is_some() && x.def().id == ID) {
        if std::mem::take(&mut x.ai.x.shk.bullet) {
            if let Some(at) = x.ai.x.shk.at {
                dupes.push((at, [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5], x.variant, x.color, x.dim, *rid));
            }
        }
    }
    if rids.is_empty() && dupes.is_empty() {
        return;
    }
    // シュルカーのいるマス（テレポート先・開く場所に選ばない。Java の isPositionBlocked と noCollision のシュルカー）
    let mut taken: Vec<(i32, [i32; 3])> = rids.iter().filter_map(|r| m.list.get(r)).filter_map(|x| x.ai.x.shk.at.map(|a| (x.dim, a))).collect();
    for rid in rids {
        let Some(mb) = m.list.get_mut(&rid) else { continue };
        let dim = mb.dim;
        // 高さの範囲（y_in）・複製を出す次元は「今の次元」で決まる。前は切り替えず、版 14 まではブロックも地上の同じ座標を読んでいた（#1545 12/25:
        // エンドのシュルカーが、付いた面が無くなったと見て、固いブロックの中へ移った）
        let _dim = crate::game::dim::enter(dim);
        let t = if dim == 0 { &mut m.terrain } else { &mut m.terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
        let age = mb.age;
        let tk: Vec<[i32; 3]> = taken.iter().filter(|(d, a)| *d == dim && Some(*a) != mb.ai.x.shk.at).map(|x| x.1).collect();
        // くっつくマスを決める・動かない（浮遊・吹き飛びでずれても戻す）
        let at = match mb.ai.x.shk.at {
            Some(a) => a,
            None => {
                place(mb);
                mb.ai.x.shk.at.unwrap_or_default()
            }
        };
        // 12/14 ごろの保存には、天井に付いたシュルカーの高さが 0.6 低い物がある（79 が 78.39〜78.40。#1545）。1 段下に付く面が
        // 無く、上のマスにあるなら、上のマスに付いていた物とみなす（前は付く面が無いと見て、読み込んだとたんに移った）
        let mut at = at;
        if std::mem::take(&mut mb.ai.x.shk.fresh) {
            let up = [at[0], at[1] + 1, at[2]];
            let mut face = find_face(t, shared, at);
            if face.is_none() && std::mem::take(&mut mb.ai.x.shk.low) {
                face = find_face(t, shared, up);
                if face.is_some() {
                    at = up;
                }
            }
            set_at(mb, at, face.unwrap_or(0));
        }
        let want = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
        if mb.pos != want {
            mb.pos = want;
        }
        mb.vel = [0.0; 3];
        // 傷でテレポート（1/4）・弾で複製
        let mut moved = false;
        if std::mem::take(&mut mb.ai.x.shk.hurt_tp) && rng.below(4) == 0 {
            moved = teleport(mb, t, shared, &tk, rng, out);
            mb.ai.x.shk.bullet = false;
        }
        if std::mem::take(&mut mb.ai.x.shk.bullet) && !moved && mb.ai.x.shk.peek > 0 && teleport(mb, t, shared, &tk, rng, out) {
            dupes.push((at, mb.pos, mb.variant, mb.color, dim, rid));
            moved = true;
        }
        // 付ける面が無くなった・開く側がふさがれた: ほかの面・無ければテレポート。自分のマスに置かれたら、面があっても移る
        let own = !moved && fills_own(shared, t.block(shared, at));
        if !moved && (own || !can_stay(t, shared, at, mb.ai.x.shk.face)) {
            if let Some(f) = (0..6).find(|&f| !own && can_stay(t, shared, at, f)) {
                mb.ai.x.shk.face = f;
                mb.meta_dirty = true;
            } else if age >= mb.ai.x.shk.retry && !teleport(mb, t, shared, &tk, rng, out) {
                mb.ai.x.shk.retry = age + 1;
            }
        }
        if moved || mb.ai.x.shk.at != Some(at) {
            let old = Some(at);
            if let (Some(n), Some(e)) = (mb.ai.x.shk.at, taken.iter_mut().find(|(d, a)| *d == dim && Some(*a) == old)) {
                e.1 = n;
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
        // 開き具合は目当てへ 1 tick 0.05 ずつ（Java の Shulker.updatePeekAmount。BDS で開き始めて 2 tick の箱が 0.0245 伸びていた）
        let goal = peek as f32 / 100.0;
        let c = mb.ai.x.shk.cur;
        mb.ai.x.shk.cur = if c < goal { (c + 0.05).min(goal) } else { (c - 0.05).max(goal) };
        if peek != old {
            mb.ai.x.shk.peek = peek;
            mb.meta_dirty = true;
            if (old == 0) != (peek == 0) {
                send_to(out, &mb.viewers, &said(mb, if peek > 0 { "shulker.open" } else { "shulker.close" }, mb.pos));
            }
        }
    }
    // 複製: 元の所に同じ色。当たった物のまわり（移ったなら移った先）に仲間が多いと出ない
    for (at, near, variant, color, dim, from) in dupes {
        let c = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
        let n = m.list.values().filter(|x| x.rid != from && x.dead.is_none() && x.dim == dim && x.def().id == ID && (0..3).all(|i| (x.pos[i] - near[i]).abs() <= CROWD)).count();
        if rng.f32() < crowded(n) {
            continue;
        }
        let Some(def) = tables().find(ID) else { continue };
        let _dim = crate::game::dim::enter(dim);
        // 付く面も先に決める: 見せるのは同じ tick の後ろなので、あとで決めると最初の 0.1 秒だけ床（0）と送る。BDS 1.26.70.3 は
        // 140 体とも最初から天井（1）と送っていた（12/26 bp/KaroDuel2。KDS は 174 体とも 0 → 1）
        let t = if dim == 0 { &mut m.terrain } else { &mut m.terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
        let face = find_face(t, shared, at);
        let r = m.spawn(shared, def, c, 0.0, true);
        if let Some(nb) = m.list.get_mut(&r) {
            nb.dim = dim;
            nb.variant = variant;
            nb.color = color;
            nb.ai.x.shk.at = face.map(|_| at);
            nb.ai.x.shk.face = face.unwrap_or(0);
        }
    }
}

/// AddActor に書く向き（体・頭・胴）。シュルカーは向きを持たず、BDS 1.26.70.3 はどの面でも -180・0・0 と送る（12/26 の記録
/// shk4b・duel2b・dup11b の 5,000 体以上。出た tick だけ 0・0・0）。前は保存の向き（90 など）をそのまま送っていた（#1545）
pub fn sent_yaw(m: &Mob) -> Option<[f32; 3]> {
    is(m).then_some([-180.0, 0.0, 0.0])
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
    /// 移り先・開く 1 マスは空気だけ（12/18 運営: ボタン・感圧板などのマスも不可）
    #[test]
    fn room_air_only() {
        let src = include_str!("shulker.rs");
        assert!(src.contains("fn room(t: &mut Terrain, sh: &Shared, f: [i32; 3]) -> bool {\n    free(t, sh, f)\n}"));
    }

    /// 開いた分の箱の伸び（BDS 1.26.70.3 で測った 12/18 #1545: 覗き 30 → 0.206・開き始め 2 tick（0.1）→ 0.0245・狙う 100 → 1.0）
    #[test]
    fn physical_peek_bds() {
        let p = super::physical_peek;
        assert!(p(0.0).abs() < 1e-6);
        assert!((p(0.3) - 0.2061).abs() < 1e-3);
        assert!((p(0.1) - 0.0245).abs() < 1e-3);
        assert!((p(1.0) - 1.0).abs() < 1e-6);
    }

    /// 仲間が 1 体までなら複製は必ず出る・6 体で出ない
    #[test]
    fn crowd_bds() {
        assert_eq!((super::crowded(0), super::crowded(1), super::crowded(6), super::crowded(9)), (0.0, 0.0, 1.0, 1.0));
        assert!((1..6).all(|n| super::crowded(n) < super::crowded(n + 1)));
    }

    #[test]
    fn table_sorted() {
        let mut v = super::NOT_ATTACH.to_vec();
        v.sort();
        assert_eq!(v, super::NOT_ATTACH);
        assert!(super::not_attachable("tinted_glass") && super::not_attachable("hard_red_stained_glass") && !super::not_attachable("stone"));
    }
}
