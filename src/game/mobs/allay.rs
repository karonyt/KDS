//! アレイの踊りと複製・渡した人の傷を受けない決まり（newmob.rs から呼ばれる）。
//!
//! - 踊り: 近くのジュークボックスが鳴り始めると踊り（Dancing 51）、止まるか離れるとやめる。もう鳴っている所へ後から来ても踊らない
//!   （BDS 1.26.70.3・par/aly3b: 鳴っている横に出したアレイは踊らず、par/aly1b: 先にいたアレイは鳴り始めた時に踊った）。
//! - 複製: 踊っているアレイにアメジストの欠片を使うと、同じ場所に 1 体増え、欠片が 1 つ減る（クリエイティブは減らない）。
//!   増えた方も元の方も 5 分は増えない（minecraft.wiki「Allay」の Allay duplication）。
//!   待ち時間は保存する（統合版の名前 AllayDuplicationCooldown）。入れ替え（USR1）も同じ保存を通る。
//! - 渡した人（is_owner）の傷は受けない（allay.json の damage_sensor）。

use super::newmob::{set_flag, Special};
use super::spots::{Kind, Spots};
use super::*;

type P = [i32; 3];

pub const F_DANCING: u32 = 51;
/// 複製の待ち（tick）
pub const COOL: u64 = 6000;
/// 踊る広さ。BDS 1.26.70.3（par/aly1b）: 横 4・7・9、上 3・9 は踊り、横 10・11・13 は踊らない。par/aly4b: 踊っている途中に 10.1 へ離れるとやめ、9 へ戻しても踊らない
const NEAR: f32 = 9.99;
const NBT: &str = "AllayDuplicationCooldown";

/// 鳴っているジュークボックスのそばにいるか（5 tick に 1 回）。印が変わった時だけ知らせる
pub(super) fn dance(m: &mut Mobs, spots: &Spots, rid: u64, out: &mut Outbox) {
    // 傷は 10 tick に 1 ずつ治る（par/aly3b: 34 tick で 14 → 17）
    if let Some(mb) = m.list.get_mut(&rid).filter(|mb| mb.dead.is_none() && mb.health < mb.max_hp() && mb.age % 10 < 5) {
        let max = mb.max_hp();
        mb.health = (mb.health + 1.0).min(max);
        send_to(out, &mb.viewers, &pk::update_attributes(rid, &[pk::Attr { name: "minecraft:health", min: 0.0, max, value: mb.health, default: max }], 0));
    }
    let mb = &m.list[&rid];
    let _dim = crate::game::dim::enter(mb.dim);
    let boxes = spots.near(mb.dim, mb.pos, NEAR, &[Kind::Jukebox]);
    if boxes.is_empty() && mb.ai.x.hush.is_empty() && !dancing(mb) {
        return;
    }
    let (on, off): (Vec<P>, Vec<P>) = boxes.into_iter().map(|b| b.0).partition(|p| crate::game::blocks::jukebox::playing(*p));
    if let Some(mb) = m.list.get_mut(&rid) {
        let go = dances(dancing(mb), &mb.ai.x.hush, &on);
        mb.ai.x.hush = off;
        set_flag(mb, F_DANCING, go);
    }
}

/// 踊るか。was = 踊っていた・hush = 前に見た時に近くで黙っていたジュークボックス・on = いま近くで鳴っている物
fn dances(was: bool, hush: &[P], on: &[P]) -> bool {
    !on.is_empty() && (was || on.iter().any(|p| hush.contains(p)))
}

/// いま増えられるか
fn ready(dancing: bool, age: u64, until: u64) -> bool {
    dancing && age >= until
}

fn dancing(m: &Mob) -> bool {
    m.ai.x.lo >> F_DANCING & 1 != 0
}

/// アメジストの欠片を使った。増えたら true（欠片はここで 1 つ減らす。増えない時は何も減らさず false）
pub(super) fn duplicate(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(mb) = ents.mobs.list.get(&target) else { return false };
    if mb.dead.is_some() || !ready(dancing(mb), mb.age, mb.ai.x.dup_until) {
        return false;
    }
    let (pos, yaw, dim, def) = (mb.pos, mb.yaw, mb.dim, mb.def);
    let Some(s) = sessions.get_mut(&id) else { return false };
    let slot = s.inv.held_slot as usize;
    let Some(mut h) = s.inv.held().cloned().filter(|h| h.count > 0 && shared.tables.name(h.id) == "minecraft:amethyst_shard") else { return false };
    // スクリプトが出すのを止めたら、欠片も待ち時間もそのまま
    if crate::script::kevents_dmg::spawn_before(def, pos, dim, "Born") {
        return false;
    }
    if s.game_mode != 1 {
        h.count -= 1;
        s.inv.set(crate::game::inventory::Inv::Main, slot, (h.count > 0).then_some(h));
        s.resend_slot(slot);
    }
    let _dim = crate::game::dim::enter(dim);
    if let Some(mb) = ents.mobs.list.get_mut(&target) {
        mb.ai.x.dup_until = mb.age + COOL;
        mb.persistent = true;
        // 元のアレイにハート（出来事 21）と音（par/aly4b）
        send_to(out, &mb.viewers, &pk::actor_event(target, 21, 0));
        send_to(out, &mb.viewers, &said(mb, "chime.amethyst_block", mb.center()));
    }
    let kid = ents.mobs.spawn(shared, def, pos, yaw, true);
    if let Some(k) = ents.mobs.list.get_mut(&kid) {
        k.ai.x.dup_until = k.age + COOL;
        let snd = said(k, "spawn", [pos[0], pos[1] + 0.51, pos[2]]);
        if let Some(mb) = ents.mobs.list.get(&target) {
            send_to(out, &mb.viewers, &snd);
        }
    }
    true
}

/// 渡した人の傷（殴る・撃つ）は受けない
pub(super) fn spares(m: &Mob, hit: &Hit) -> bool {
    m.def().special == Special::Allay && m.ai.x.owner.is_some() && hit.player.map(|p| p.0) == m.ai.x.owner
}

pub(super) fn save(m: &Mob, c: &mut Compound) {
    c.insert(NBT, Value::Long(m.ai.x.dup_until.saturating_sub(m.age) as i64));
}

pub(super) fn load(m: &mut Mob, c: &Compound) {
    m.ai.x.dup_until = m.age + c.int(NBT).unwrap_or(0).clamp(0, COOL as i64) as u64;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 鳴り始めにいた時だけ踊る() {
        let b = [1, 2, 3];
        assert!(!dances(false, &[], &[b]));
        assert!(dances(false, &[b], &[b]));
        assert!(dances(true, &[], &[b]));
        assert!(!dances(true, &[b], &[]));
    }

    #[test]
    fn 待ちが終わるまで増えない() {
        assert!(ready(true, 0, 0));
        assert!(!ready(false, 0, 0));
        assert!(!ready(true, 5999, 6000));
        assert!(ready(true, 6000, 6000));
    }
}
