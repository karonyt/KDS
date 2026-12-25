//! Java の入力を統合版と同じ道へ（JAVA-PARITY.md の③組）。play.rs の handle・sync から呼ぶ。
//! - 動き: MOVE_PLAYER の印（bit0 地面・bit1 横にぶつかった）・上がり方・PLAYER_INPUT の跳ぶキー → 統合版の入力の印（input_flags）
//!   にして survival::on_input へ（スクリプトの isOnGround・isJumping、playerButtonInput の Jump、走る・泳ぐの腹の減り）。
//! - エリトラ: PLAYER_COMMAND の START_FALL_FLYING（6）→ 統合版の START_GLIDING と同じ（エリトラが無い・壊れかけなら断る・
//!   滑空中は落下距離 1・着地で終わる・耐久が減る・壁にぶつかると痛い。survival.rs）。
//!   花火の加速: 付いた花火に「付いている相手」（FireworkRocketEntity の data 9）を送ると、Java のクライアントが自分で加速する
//!   （統合版も加速はクライアントがする）。
//! - 盾: Java は右クリック（USE_ITEM。左手の盾なら hand 1）で構え、放す（PLAYER_ACTION 6）でやめる。統合版はしゃがむ＋盾。
//!   どちらでも body.blocking（防ぐのは統合版と同じ処理）。左手の独自の盾（行動パックの長く使う物）は、アドオンが構えを数えるので、
//!   使い始め・放した・やめたの出来事（itemStartUse・itemReleaseUse・itemStopUse）を左手の物で出す。
//! - ブラシ: 押している間、10 tick ごとに見ているブロックへのクリックを足す（クライアントは最初の 1 回しか送らない）。
//! - 防具・エリトラ: 右手の物は統合版と同じ survival::click_air（スクリプトの itemUse・束縛の呪い・固定した物もそちら）。
//! - 壊す時間: 統合版と同じくサーバーが数え（anticheat::blocks の進み。毎 tick・水中/空中・道具の持ち替えも見る）、
//!   時間が来たらサーバーが壊す。Java の「壊し終えた（3）」はその時間まで待たせる（早すぎても戻さず、時間が来たら壊す）。
//!   届く距離・速すぎるの検査も統合版と同じ（anticheat::blocks::may_break）。
//! - inputpermission: 動き・跳ぶを止めたら Java の自分の属性（movement_speed・jump_strength）を 0 に。しゃがむ・降りるは受け取らない。
use super::codec::W;
use super::data::JavaData;
use crate::game::session::{Event, Session, Shared};
use crate::proto::packets::input as fl;

#[derive(Default)]
pub(crate) struct State {
    /// 跳ぶキー（PLAYER_INPUT 0x10）
    pub jump_key: bool,
    /// PLAYER_INPUT のキー（前 1・後 2・左 4・右 8・跳ぶ 16・しゃがむ 32・走る 64）。統合版の入力の印へ（key_bits）
    pub keys: u8,
    /// 跳んで上がっている途中
    rising: bool,
    /// 盾を構えている（右クリックを押している）
    shield: bool,
    /// 左手の独自の盾などを使っている（始めた tick・物の番号）
    off_use: Option<(u64, i16)>,
    /// ブラシではいている（始めた tick）
    brush: Option<u64>,
    /// 直前にした事（した tick・腕を振る理由）。このあとの PUNCH の理由になる
    did: Option<(u64, &'static str)>,
    /// 掘っている間の腕の振りを最後に出した tick
    swung: u64,
    /// 送った inputpermission のビット
    locks_sent: u32,
    /// 「付いている相手」を送った花火
    rockets: Vec<u64>,
    /// 待ちの絵を送った独自の物の分類と、終わる tick（body.age）
    cool: Vec<(&'static str, u64)>,
}

fn bit(f: u32) -> u128 {
    1u128 << f
}

/// inputpermission のビット（cmd_more.rs の LOCKS）
const LOCK_MOVEMENT: u32 = 1 << 2;
const LOCK_LATERAL: u32 = 1 << 4;
const LOCK_SNEAK: u32 = 1 << 5;
const LOCK_JUMP: u32 = 1 << 6;
const LOCK_DISMOUNT: u32 = 1 << 8;

/// しゃがむ・降りるを止められているか（ride.rs の input が見る）
pub(crate) fn sneak_locked(s: &Session) -> bool {
    s.input_locks & LOCK_SNEAK != 0
}
pub(crate) fn dismount_locked(s: &Session) -> bool {
    s.input_locks & LOCK_DISMOUNT != 0
}

/// MOVE_PLAYER を受けたあと（位置・向きは play.rs が入れた）
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_move(st: &mut State, s: &mut Session, shared: &Shared, was_ground: bool, ground: bool, hcol: bool, before: [f32; 3], had_pos: bool) {
    let mut f: u128 = 0;
    if s.body.sneaking {
        f |= bit(fl::SNEAKING);
    }
    if ground {
        f |= bit(fl::VERTICAL_COLLISION);
    }
    if hcol {
        f |= bit(fl::HORIZONTAL_COLLISION);
    }
    if st.jump_key {
        f |= bit(fl::JUMPING);
    }
    if s.body.sprinting {
        f |= bit(fl::SPRINTING);
    }
    f |= key_bits(st.keys);
    let dy = s.position[1] - before[1];
    if had_pos && was_ground && !ground && dy > 0.2 && !s.body.flying && s.body.riding.is_none() {
        f |= bit(fl::START_JUMPING);
        st.rising = true;
    } else if ground || (had_pos && dy <= 0.0) {
        st.rising = false;
    }
    // 跳んで上がっている間は「跳んでいる」（キーの印が来ない場合も）
    if st.rising {
        f |= bit(fl::JUMPING);
    }
    if s.body.gliding && ground {
        f |= bit(fl::STOP_GLIDING);
    }
    // 泳ぐ: Java は水の中で走ると泳ぐ（専用のパケットは無い）
    let swim = s.body.sprinting && s.body.in_water();
    if swim && !s.body.swimming {
        f |= bit(fl::START_SWIMMING);
    } else if !swim && s.body.swimming {
        f |= bit(fl::STOP_SWIMMING);
    }
    set_flags(s, f);
    crate::game::survival::on_input(s, shared, f, before);
    shield_after(st, s, shared);
}

/// PLAYER_INPUT のキー → 統合版の入力の印（Up・Down・Left・Right・JumpDown・SneakDown・SprintDown）
fn key_bits(k: u8) -> u128 {
    let mut f = 0;
    for (m, b) in [(1u8, fl::UP), (2, fl::DOWN), (4, fl::LEFT), (8, fl::RIGHT), (16, fl::JUMP_DOWN), (32, fl::SNEAK_DOWN), (64, fl::SPRINT_DOWN)] {
        if k & m != 0 {
            f |= bit(b);
        }
    }
    f
}

const KEY_MASK: u128 = (1 << fl::UP) | (1 << fl::DOWN) | (1 << fl::LEFT) | (1 << fl::RIGHT) | (1 << fl::JUMP_DOWN) | (1 << fl::SNEAK_DOWN) | (1 << fl::SPRINT_DOWN) | (1 << fl::SNEAKING);

/// 入力の印を入れ替える（スクリプトの karo.afterEvents.playerInput・playerButtonInput は前と比べて出す）
fn set_flags(s: &mut Session, f: u128) {
    let prev = s.input_flags;
    crate::script::kevents::input(s, prev, f);
    crate::script::events::buttons(s, prev, f);
    s.input_flags = f;
}

/// PLAYER_INPUT（ride::input のあと。しゃがむは body.sneaking に入っている）: キーの印だけ入れ替える
pub(crate) fn keys(st: &mut State, s: &mut Session, k: u8) {
    let k = if sneak_locked(s) { k & !0x20 } else { k };
    st.keys = k;
    let mut f = (s.input_flags & !KEY_MASK) | key_bits(k);
    if s.body.sneaking {
        f |= bit(fl::SNEAKING);
    }
    set_flags(s, f);
}

/// その時だけの印（腕を振った・使った）を入力の印として知らせる（karo.afterEvents.playerInput の pressed。印は残さない）
pub(crate) fn pulse(s: &Session, b: u32) {
    crate::script::kevents::input(s, s.input_flags, s.input_flags | bit(b));
}

/// PLAYER_COMMAND の START_FALL_FLYING（6）
pub(crate) fn fall_flying(st: &mut State, s: &mut Session, shared: &Shared) {
    if s.body.gliding || s.dead {
        return;
    }
    let mut f = bit(fl::START_GLIDING);
    if s.body.sneaking {
        f |= bit(fl::SNEAKING);
    }
    pulse(s, fl::START_GLIDING);
    let p = s.position;
    crate::game::survival::on_input(s, shared, f, p);
    shield_after(st, s, shared);
}

fn holds_shield(s: &Session, shared: &Shared, hand: Option<i32>) -> bool {
    let id = shared.tables.shield_id;
    let off = s.inv.offhand.first().and_then(|x| x.as_ref()).is_some_and(|x| x.id == id);
    let main = s.inv.held().is_some_and(|x| x.id == id);
    match hand {
        Some(0) => main,
        Some(_) => off,
        None => main || off,
    }
}

/// USE_ITEM（右クリック）: 盾を構える・左手の物を使う。右手の物は、このあと呼んだ側が統合版と同じ道（click_air_or_defer）へ回す
/// （前は、右手の防具・エリトラ・盾をここで済ませていて、アドオンの itemUse が出ず、止めることもできなかった）
pub(crate) fn use_item(st: &mut State, s: &mut Session, shared: &Shared, hand: i32) {
    if hand != 0 && (equip_off(s, shared) || use_off(st, s, shared)) {
        return;
    }
    if holds_shield(s, shared, Some(hand)) {
        st.shield = true;
        shield_after(st, s, shared);
    }
}

/// 左手の防具・エリトラを着る（Java だけの使い方。統合版は左手の物を使えない）。着ていた物と入れ替える。
/// 束縛の呪いの物を着ている・固定した物（item_lock slot）は、右手の時（survival::click_air）と同じく動かさない
fn equip_off(s: &mut Session, shared: &Shared) -> bool {
    use crate::game::inventory::{bound, lock_of, Inv};
    let Some(st) = s.inv.get(Inv::Offhand, 0).cloned() else { return false };
    let Some(to) = crate::game::survival::armour_slot(shared, st.id) else { return false };
    let old = s.inv.get(Inv::Armor, to).cloned();
    let stuck = s.game_mode != 1 && old.as_ref().is_some_and(bound);
    if s.game_mode == 6 || stuck || lock_of(&st) == 1 || old.as_ref().is_some_and(|o| lock_of(o) == 1) {
        return true;
    }
    let worn = s.worn();
    s.inv.set(Inv::Armor, to, Some(st));
    s.inv.set(Inv::Offhand, 0, old);
    s.equip_sounds(&worn, &shared.tables);
    s.events.push(Event::Equipment);
    hand_used(s, shared, "UseItem");
    true
}

/// 左手の、押している間ずっと使う独自の物（Earth の盾）を使い始める。撃つ物は左手では使わない（rpack.rs の held_long と同じ見分け方）
fn use_off(st: &mut State, s: &mut Session, shared: &Shared) -> bool {
    use crate::script::events as ev;
    let Some(h) = s.inv.offhand.first().cloned().flatten() else { return false };
    let Some(x) = crate::game::bp::item::get(shared.tables.name(h.id)) else { return false };
    if s.dead || s.game_mode == 6 || !x.ammo.is_empty() || !super::rpack::held_long(x) {
        return false;
    }
    if st.off_use.is_none() {
        st.off_use = Some((s.body.age, h.id));
        ev::item_use(ev::k::USE_START, s, shared, Some(&h), x.use_ticks.unwrap_or(0) as i64);
    }
    true
}

/// 左手の物を使うのをやめた（let_go = 右クリックを放した。違えば、左手の物が替わった・倒れた）
fn off_done(st: &mut State, s: &Session, shared: &Shared, let_go: bool) {
    use crate::script::events as ev;
    let Some((start, id)) = st.off_use.take() else { return };
    let h = s.inv.offhand.first().and_then(|x| x.as_ref()).filter(|x| x.id == id).cloned();
    // 残りの長さ（survival.rs の use_len）
    let dur = (h.as_ref().map_or(0, |h| crate::game::survival::use_len(shared, h)) - s.body.age.saturating_sub(start) as i64).max(0);
    if let_go {
        ev::item_use(ev::k::USE_REL, s, shared, h.as_ref(), dur);
    }
    ev::item_stop(s, shared, h.as_ref(), dur);
}

/// ホットバーを持ち替えた: 右手で構えていた盾をおろす。左手の盾はそのまま続く（本物の Java のサーバーと同じ）
pub(crate) fn switched(st: &mut State, s: &mut Session, shared: &Shared) {
    if st.shield && !holds_shield(s, shared, Some(1)) {
        st.shield = false;
        s.body.blocking = false;
    }
}

// ---- 腕を振る ----
//
// 26.3 のクライアントは、左クリック（殴る・掘る・空振り）で振ったときだけ PUNCH を送る（中身は無い。掘っている間は毎 tick）。
// 右クリックで振る腕は、クライアントは自分の画面で動かすだけで何も送らず、サーバーがほかの人に見せる
// （ServerGamePacketListenerImpl の handleUseItemOn・handleUseItem・handleInteract の swingAndResetAttackStrength）。
// 統合版のクライアントはどちらも Animate を送ってきて、振った理由も自分で書いてくる（スクリプトの playerSwingStart の swingSource）。
// 前は PUNCH をどれも "None"（掘っている途中だけ "Mine"）と伝え、右クリックの分は出していなかったので、
// 理由を見て動くアドオン（殴ったときだけの技・使ったときだけの技）が Java の人では動かなかった

/// した事を覚える（このあとの PUNCH の理由）
pub(crate) fn mark(st: &mut State, s: &Session, what: &'static str) {
    st.did = Some((s.tick, what));
}

/// PUNCH の理由。殴った・捨てたは、すぐあとの 1 回だけ。掘るほうは、掘り終わってから次を掘り始めるまでクライアントが 5 tick 待ち、
/// その間も毎 tick 振るので、少し長く見る
fn why(did: Option<(u64, &'static str)>, digging: bool, now: u64) -> &'static str {
    match did {
        Some((t, w)) if w != "Mine" && now <= t + 1 => w,
        Some((t, "Mine")) if now <= t + 6 => "Mine",
        _ if digging => "Mine",
        _ => "None",
    }
}

/// PUNCH: ほかの人に見せる・チート対策（キルオーラ）・スクリプトの playerSwingStart
pub(crate) fn punch(st: &mut State, s: &mut Session, shared: &Shared) {
    crate::game::anticheat::combat::note_swing(s);
    let now = s.tick;
    let src = why(st.did, s.body.breaking.is_some(), now);
    match src {
        // 腕の動きは 1 回 6 tick で、半分過ぎるまで次は始まらない（26.3 の LivingEntity.SwingState.startIfAble）
        "Mine" if now < st.swung + 4 => return,
        "Mine" => st.swung = now,
        // karo.afterEvents.playerInput: 空振り（統合版の MissedSwing に当てる）
        "None" => pulse(s, fl::MISSED_SWING),
        _ => st.did = None,
    }
    s.events.push(Event::Broadcast(crate::proto::packets::animate(1, s.runtime_id, 0.0)));
    crate::script::events::swing(s, shared, src);
}

/// 右クリックで腕を振った（置く・触る・使う）: ほかの人に見せて、スクリプトの playerSwingStart を出す。ブラシは振らない（はく姿勢で見える）
pub(crate) fn hand_used(s: &mut Session, shared: &Shared, src: &str) {
    if s.dead || holds_brush(s, shared) {
        return;
    }
    s.events.push(Event::Broadcast(crate::proto::packets::animate(1, s.runtime_id, 0.0)));
    crate::script::events::swing(s, shared, src);
}

/// 何もない所で使う前（いまの出来事の数・着る物や白紙の地図か）。after_use と組で使う
pub(crate) fn before_use(s: &Session, shared: &Shared) -> (usize, bool) {
    let swap = s.inv.held().is_some_and(|h| crate::game::survival::armour_slot(shared, h.id).is_some() || shared.tables.name(h.id) == "minecraft:empty_map");
    (s.events.len(), swap)
}

/// 何もない所で使ったあと: 投げた・釣り竿・花火で進んだ・着た・地図にしたなら腕を振る。食べる・弓・盾・望遠鏡・角笛では振らない
/// （本物の Java では、使った結果が SUCCESS の物は振り、CONSUME の物は振らない）
pub(crate) fn after_use(s: &mut Session, shared: &Shared, (from, swap): (usize, bool)) {
    let mut src = None;
    for e in s.events.iter().skip(from) {
        match e {
            Event::Throw(_) | Event::BpShoot(..) | Event::EnderEye(_) => src = Some("ThrowItem"),
            Event::Fish | Event::Firework(..) if src.is_none() => src = Some("UseItem"),
            Event::Equipment if swap && src.is_none() => src = Some("UseItem"),
            _ => {}
        }
    }
    if let Some(src) = src {
        hand_used(s, shared, src);
    }
}

/// PLAYER_ACTION の STAB: 槍で突く。殴る ATTACK も PUNCH も来ない（クライアントは自分の画面で突くだけ）。待ち（突きの間隔）とランジは
/// 統合版の突き（UseAsAttack）と同じ道、当たりは spear::stab。5 tick 早い突きまで通すのは本物と同じ（ServerPlayer.cannotAttackWithItem の 5）
pub(crate) fn stab(s: &mut Session, shared: &Shared) {
    let spear = s.inv.held().is_some_and(|h| crate::game::spear::jab_cooldown(shared.tables.name(h.id)).is_some());
    if !spear || s.dead || s.game_mode == 6 || s.body.age + 5 < s.body.spear_ready {
        return;
    }
    s.body.spear_ready = s.body.spear_ready.min(s.body.age);
    crate::game::spear::use_as_attack(s, shared);
    crate::game::anticheat::combat::note_swing(s);
    s.events.push(Event::Stab);
    s.events.push(Event::Broadcast(crate::proto::packets::animate(1, s.runtime_id, 0.0)));
    crate::script::events::swing(s, shared, "Attack");
}

#[cfg(test)]
mod swing_tests {
    use super::why;

    #[test]
    fn punch_reason() {
        // 殴ったすぐあと（同じ tick か次の tick）
        assert_eq!(why(Some((10, "Attack")), false, 10), "Attack");
        assert_eq!(why(Some((10, "Attack")), true, 11), "Attack");
        assert_eq!(why(Some((10, "Attack")), false, 12), "None");
        assert_eq!(why(Some((10, "DropItem")), false, 10), "DropItem");
        // 掘っている間と、次のブロックを掘り始めるまで
        assert_eq!(why(Some((10, "Mine")), true, 40), "Mine");
        assert_eq!(why(Some((10, "Mine")), false, 16), "Mine");
        assert_eq!(why(Some((10, "Mine")), false, 17), "None");
        // 何もしていない
        assert_eq!(why(None, false, 5), "None");
        assert_eq!(why(None, true, 5), "Mine");
    }
}

// ---- ブラシ ----

/// 本物の Java のクライアントは、ブラシでブロックを右クリックすると USE_ITEM_ON を 1 回だけ送って「使っている」になり、放すまで何も送らない
/// （26.3 の BrushItem。10 tick に 1 回はき、200 tick で終わる）。統合版は押している間クリックをくり返し送ってきて、KDS は 1 回のクリックで
/// 1 回はく（game/blocks/brush.rs。10 回で掘り終わる）。だから Java の人の分は、ここで放すまでクリックを足す
const BRUSH_EVERY: u64 = 10;
const BRUSH_FOR: u64 = 200;

fn holds_brush(s: &Session, shared: &Shared) -> bool {
    s.inv.held().is_some_and(|h| shared.tables.name(h.id) == "minecraft:brush")
}

/// USE_ITEM_ON（右手）のあと: ブラシなら、はき始める
pub(crate) fn brush_start(st: &mut State, s: &Session, shared: &Shared) {
    st.brush = (holds_brush(s, shared) && s.game_mode != 6).then_some(s.tick);
}

/// 毎 tick（play.rs の input_tick）: はいている間、見ているブロックへのクリックを足す。何も見ていなければやめる（クライアントもそこでやめる）。
/// 足したクリックの位置と面を返す（自分ではく音はクライアントが鳴らすので、送らないため）
pub(crate) fn brush_tick(st: &mut State, s: &mut Session, shared: &Shared) -> Option<([i32; 3], u8)> {
    let from = st.brush?;
    let age = s.tick.saturating_sub(from);
    if s.dead || age >= BRUSH_FOR || !holds_brush(s, shared) {
        st.brush = None;
        return None;
    }
    if age == 0 || age % BRUSH_EVERY != 0 {
        return None;
    }
    let reach = if s.game_mode == 1 { 5.0 } else { 4.5 };
    let Some((pos, face, click)) = looked_at(s, shared, reach) else {
        st.brush = None;
        return None;
    };
    let held = s.inv.held().map(|h| crate::proto::packets::HeldItem { network_id: h.id, meta: h.meta, block_rid: h.block_rid })?;
    // trigger 2 = 押し続けの繰り返し（スクリプトの isFirstEvent は false になる。統合版と同じ）
    let u = crate::proto::packets::UseItem { action: 0, pos, face, hotbar: s.inv.held_slot as i32, held, block_rid: 0, player_pos: s.position, click, trigger: 2, predicted: true };
    s.use_item(u, crate::game::session::UseVia::Packet, shared);
    Some((pos, face))
}

/// 目から見ている向きへたどって、最初に当たるブロック（位置・面・ブロックの中の当たった所）
fn looked_at(s: &Session, shared: &Shared, reach: f32) -> Option<([i32; 3], u8, [f32; 3])> {
    let w = shared.world()?;
    let (y, p) = (s.yaw.to_radians(), s.pitch.to_radians());
    let (eye, dir) = (crate::game::survival::eye_pos(s, shared), [-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]);
    let mut last = [i32::MIN; 3];
    let mut t = 0.0f32;
    while t <= reach {
        let q = [(eye[0] + dir[0] * t).floor() as i32, (eye[1] + dir[1] * t).floor() as i32, (eye[2] + dir[2] * t).floor() as i32];
        t += 0.05;
        if q == last {
            continue;
        }
        last = q;
        let r = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
        let hit = shared
            .tables
            .boxes(r, shared.air)
            .iter()
            .filter_map(|b| {
                let at = |i: usize| q[i] as f32 + b[i];
                let (lo, hi) = ([at(0), at(1), at(2)], [q[0] as f32 + b[3], q[1] as f32 + b[4], q[2] as f32 + b[5]]);
                crate::game::anticheat::ray_aabb(eye, dir, lo, hi).map(|d| (d, lo, hi))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((d, lo, hi)) = hit else { continue };
        if d > reach {
            return None;
        }
        let h = [eye[0] + dir[0] * d, eye[1] + dir[1] * d, eye[2] + dir[2] * d];
        return Some((q, face_of(h, lo, hi), [h[0] - q[0] as f32, h[1] - q[1] as f32, h[2] - q[2] as f32]));
    }
    None
}

/// 箱のどの面に当たったか（0 下・1 上・2 北 −z・3 南 +z・4 西 −x・5 東 +x）: いちばん近い面
fn face_of(h: [f32; 3], lo: [f32; 3], hi: [f32; 3]) -> u8 {
    let d = [(h[1] - lo[1]).abs(), (h[1] - hi[1]).abs(), (h[2] - lo[2]).abs(), (h[2] - hi[2]).abs(), (h[0] - lo[0]).abs(), (h[0] - hi[0]).abs()];
    (0..6).min_by(|&a, &b| d[a].total_cmp(&d[b])).unwrap_or(1) as u8
}

/// PLAYER_ACTION 6（使うのをやめた）
pub(crate) fn release(st: &mut State, s: &mut Session, shared: &Shared) {
    st.brush = None;
    off_done(st, s, shared, true);
    if st.shield {
        st.shield = false;
        s.body.blocking = false;
        shield_after(st, s, shared);
    }
}

/// 構えている間は body.blocking を立てる（on_input はしゃがむ＋盾で決め直すので、そのあとに重ねる）
fn shield_after(st: &mut State, s: &mut Session, shared: &Shared) {
    if !st.shield {
        return;
    }
    if !holds_shield(s, shared, None) || s.dead {
        st.shield = false;
        return;
    }
    let b = &mut s.body;
    b.blocking = b.age >= b.shield_ready && b.using.is_none();
}

// ---- 壊す ----

/// 断った: 返す位置のブロックを送り直す（play.rs）
pub(crate) type Resend = Option<[i32; 3]>;

/// PLAYER_ACTION 0（壊し始め）
pub(crate) fn dig_start(s: &mut Session, shared: &Shared, pos: [i32; 3], face: u8) -> Resend {
    use crate::game::anticheat::blocks;
    if s.dead || !matches!(s.game_mode, 0 | 1 | 2) {
        return Some(pos);
    }
    // スクリプトの entityHitBlock（統合版の 0 = 叩いた）
    crate::script::events::hit_block(s, shared, pos, face as i32);
    if s.game_mode == 1 {
        if blocks::may_break(s, shared, pos, 13) {
            s.events.push(Event::Break(pos));
            return None;
        }
        return Some(pos);
    }
    if let Some((old, _, _)) = s.body.breaking.take() {
        if old != pos {
            s.events.push(Event::Crack(old, false));
        }
    }
    let b = shared.world().and_then(|w| w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
    if b == shared.air {
        return None;
    }
    blocks::start(s, pos, true);
    let t = crate::game::players::break_ticks(s, shared, b);
    if t <= 1.0 {
        // すぐ壊れる物（Java も始めた tick に壊したと予測する）
        if blocks::may_break(s, shared, pos, 26) {
            blocks::stop(s);
            s.events.push(Event::Break(pos));
            return None;
        }
        blocks::stop(s);
        return Some(pos);
    }
    // 壊れないブロック（硬さ −1。t が無限）は数えない
    s.body.breaking = t.is_finite().then_some((pos, s.tick, t.ceil() as u64));
    s.events.push(Event::Crack(pos, true));
    None
}

/// PLAYER_ACTION 2（やめた）
pub(crate) fn dig_abort(s: &mut Session) {
    if let Some((p, _, _)) = s.body.breaking.take() {
        s.events.push(Event::Crack(p, false));
    }
    crate::game::anticheat::blocks::stop(s);
}

/// PLAYER_ACTION 3（壊し終えた）: 時間が来ていれば壊す。まだなら叩き続けている扱いで待つ（tick が時間で壊す）
pub(crate) fn dig_stop(s: &mut Session, shared: &Shared, pos: [i32; 3]) -> Resend {
    match s.body.breaking {
        Some((p, _, _)) if p == pos => {
            if due(s, shared) {
                return finish(s, shared);
            }
            None
        }
        // 叩いていない所を壊したと言ってきた
        _ => Some(pos),
    }
}

fn due(s: &Session, shared: &Shared) -> bool {
    let Some((p, start, need)) = s.body.breaking else { return false };
    let ac = crate::game::anticheat::cfg();
    if ac.block.on() && ac.break_time && s.ac.bk.pos == Some(p) {
        crate::game::anticheat::blocks::server_done(s, shared, 2.0)
    } else {
        s.tick + 2 >= start + need
    }
}

fn finish(s: &mut Session, shared: &Shared) -> Resend {
    let Some((p, _, _)) = s.body.breaking else { return None };
    if crate::game::anticheat::blocks::may_break(s, shared, p, 26) {
        s.body.breaking = None;
        crate::game::anticheat::blocks::stop(s);
        s.events.push(Event::Break(p));
        None
    } else {
        s.body.breaking = None;
        crate::game::anticheat::blocks::stop(s);
        s.events.push(Event::Crack(p, false));
        Some(p)
    }
}

/// 毎 tick（mod.rs）: 壊す進みを数え、時間が来たら壊す
pub(crate) fn tick(st: &mut State, s: &mut Session, shared: &Shared) -> Resend {
    munch(s, shared);
    // 左手の物が替わった・倒れた: 使うのをやめる
    if st.off_use.is_some_and(|(_, id)| s.dead || s.inv.offhand.first().and_then(|x| x.as_ref()).is_none_or(|h| h.id != id)) {
        off_done(st, s, shared, false);
    }
    if s.body.breaking.is_none() {
        return None;
    }
    if s.dead {
        dig_abort(s);
        return None;
    }
    crate::game::anticheat::blocks::advance(s, shared);
    if due(s, shared) {
        return finish(s, shared);
    }
    None
}

// ---- inputpermission ----

/// 止めた入力が変わったら、自分の属性（26.3 の ATTRIBUTE: 19 jump_strength・26 movement_speed）を送る
pub(crate) fn locks(st: &mut State, s: &Session, data: &JavaData) -> Option<W> {
    if s.input_locks == st.locks_sent {
        return None;
    }
    st.locks_sent = s.input_locks;
    let still = s.input_locks & (LOCK_MOVEMENT | LOCK_LATERAL) != 0;
    let nojump = s.input_locks & (LOCK_MOVEMENT | LOCK_JUMP) != 0;
    let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_UPDATE_ATTRIBUTES"));
    w.varint(super::ents::eid(s.runtime_id)).varint(2);
    w.varint(26).f64(if still { 0.0 } else { 0.1 }).varint(0);
    w.varint(19).f64(if nojump { 0.0 } else { 0.42 }).varint(0);
    Some(w)
}

/// 動きを止められているのに動いた（Java のクライアントは止まらない改造もできる）: 戻す先
pub(crate) fn held_still(s: &Session, before: [f32; 3]) -> Option<[f32; 3]> {
    if s.input_locks & LOCK_MOVEMENT == 0 || s.game_mode == 1 || s.game_mode == 6 {
        return None;
    }
    let (dx, dz) = (s.position[0] - before[0], s.position[2] - before[2]);
    (dx * dx + dz * dz > 0.04).then_some(before)
}

// ---- 食べている・飲んでいる ----

/// 食べる長さ len・残り left の tick に、音とかけらを出すか（Consumable.shouldEmitParticlesAndSounds）
fn chews(len: u64, left: u64) -> bool {
    len.saturating_sub(left) > (len as f32 * 0.21875) as u64 && left % 4 == 0
}

/// 食べている・飲んでいる間、まわりへ ActorEvent 57 を配る（data = 物の番号 << 16 | meta）。統合版の人は、本人のクライアントが送ってきた
/// 57 を session.rs が配っている。Java のクライアントは送ってこないので、まわりに音もかけらも届いていなかった
fn munch(s: &mut Session, shared: &Shared) {
    let Some((start, id)) = s.body.using.filter(|_| !s.dead) else { return };
    let foods = &shared.body.foods;
    if !foods.by_id.contains_key(&id) && foods.milk != Some(id) && !matches!(shared.tables.name(id), "minecraft:potion" | "minecraft:ominous_bottle") {
        return;
    }
    let Some(h) = s.inv.held().filter(|h| h.id == id) else { return };
    let len = crate::game::survival::use_len(shared, h).max(0) as u64;
    let done = s.body.age.saturating_sub(start);
    if done < len && chews(len, len - done) {
        let d = (id as i32) << 16 | (h.meta & 0xffff) as i32;
        s.events.push(Event::Broadcast(crate::proto::packets::actor_event(s.runtime_id, 57, d)));
    }
}

// ---- 独自の物の待ち時間 ----

/// 独自の物（撃つ・投げる）の待ちが始まったら、その分類と長さを返す。統合版は自分のクライアントが絵を出すので、サーバーは何も送っていない
pub(crate) fn cooled(st: &mut State, s: &Session, shared: &Shared) -> Option<(&'static str, u32)> {
    let now = s.body.age;
    st.cool.retain(|c| now < c.1);
    let x = crate::game::bp::item::get(shared.tables.name(s.inv.held()?.id))?;
    let (cat, len) = x.cooldown.as_ref()?;
    if !crate::game::bp::item::cooling(s.runtime_id, x, now) || st.cool.iter().any(|c| c.0 == cat) {
        return None;
    }
    st.cool.push((cat, now + *len as u64));
    Some((cat, *len))
}

// ---- 花火 ----

/// 自分に付いた花火に「付いている相手」を送る（SET_ENTITY_DATA。花火が見えてから）
pub(crate) fn rockets(st: &mut State, me: crate::nethernet::server::ConnId, rid: u64, m: &crate::game::mobs::Mobs, seen: &dyn Fn(u64) -> bool, data: &JavaData) -> Vec<W> {
    let mut out = vec![];
    st.rockets.retain(|r| m.rockets.contains_key(r));
    for r in m.rockets.values() {
        if r.attached != Some(me) || st.rockets.contains(&r.rid) || !seen(r.rid) {
            continue;
        }
        st.rockets.push(r.rid);
        let mut w = W::packet(data.pid("play", "clientbound", "CLIENTBOUND_SET_ENTITY_DATA"));
        // data 9 = DATA_ATTACHED_TO_TARGET（OptionalUnsignedInt: 値 + 1、無しは 0）
        w.varint(super::ents::eid(r.rid)).u8(9).varint(OPT_UINT).varint(super::ents::eid(rid) + 1).u8(0xff);
        out.push(w);
    }
    out
}

/// EntityDataSerializers の OPTIONAL_UNSIGNED_INT の番号（26.3。meta.rs の PARTICLES 17・VILLAGER 18 の次、POSE 20 の前）
const OPT_UINT: i32 = 19;

#[cfg(test)]
mod tests {
    /// 32 tick の食べ物は、残り 24 から 4 tick ごとに鳴る（使い始めの 7 tick は鳴らない）
    #[test]
    fn chewing_beats() {
        let at: Vec<u64> = (0..32).rev().map(|d| 32 - d).filter(|&left| super::chews(32, left)).collect();
        assert_eq!(at, [4, 8, 12, 16, 20, 24]);
    }
}
