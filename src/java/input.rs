//! Java の入力を統合版と同じ道へ（JAVA-PARITY.md の③組）。play.rs の handle・sync から呼ぶ。
//! - 動き: MOVE_PLAYER の印（bit0 地面・bit1 横にぶつかった）・上がり方・PLAYER_INPUT の跳ぶキー → 統合版の入力の印（input_flags）
//!   にして survival::on_input へ（スクリプトの isOnGround・isJumping、playerButtonInput の Jump、走る・泳ぐの腹の減り）。
//! - エリトラ: PLAYER_COMMAND の START_FALL_FLYING（6）→ 統合版の START_GLIDING と同じ（エリトラが無い・壊れかけなら断る・
//!   滑空中は落下距離 1・着地で終わる・耐久が減る・壁にぶつかると痛い。survival.rs）。
//!   花火の加速: 付いた花火に「付いている相手」（FireworkRocketEntity の data 9）を送ると、Java のクライアントが自分で加速する
//!   （統合版も加速はクライアントがする）。
//! - 盾: Java は右クリック（USE_ITEM。左手の盾なら hand 1）で構え、放す（PLAYER_ACTION 6）でやめる。統合版はしゃがむ＋盾。
//!   どちらでも body.blocking（防ぐのは統合版と同じ処理）。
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
    /// 送った inputpermission のビット
    locks_sent: u32,
    /// 「付いている相手」を送った花火
    rockets: Vec<u64>,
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

/// USE_ITEM（右クリック）: 盾なら構えて true（ほかの使い方はしない）
pub(crate) fn use_item(st: &mut State, s: &mut Session, shared: &Shared, hand: i32) -> bool {
    if equip(s, shared, hand) {
        return true;
    }
    if !holds_shield(s, shared, Some(hand)) {
        return false;
    }
    st.shield = true;
    shield_after(st, s, shared);
    true
}

/// 右クリックで防具・エリトラ・頭を着る（Java の Equippable。着ていた物と入れ替える）。統合版はクライアントが入れ替えを送る
fn equip(s: &mut Session, shared: &Shared, hand: i32) -> bool {
    use crate::game::inventory::{window, Inv};
    let (inv, slot) = if hand == 0 { (Inv::Main, s.inv.held_slot as usize) } else { (Inv::Offhand, 0) };
    let Some(st) = s.inv.get(inv, slot).cloned() else { return false };
    let name = shared.tables.name(st.id);
    let to = match shared.tables.info(st.id).and_then(|i| i.armour.as_deref()) {
        Some("head") => 0,
        Some("chest") => 1,
        Some("legs") => 2,
        Some("feet") => 3,
        _ if name == "minecraft:elytra" => 1,
        _ if name.ends_with("_head") || name.ends_with("_skull") => 0,
        _ => return false,
    };
    let worn = s.worn();
    let old = s.inv.get(Inv::Armor, to).cloned();
    s.inv.set(Inv::Armor, to, Some(st));
    s.inv.set(inv, slot, old);
    s.equip_sounds(&worn, &shared.tables);
    let t = &shared.tables;
    let a = crate::game::inventory::inventory_content(window::ARMOUR, &s.inv.armor, t);
    s.queue(a);
    let (w, sl) = if inv == Inv::Main { (window::INVENTORY, &s.inv.main) } else { (window::OFFHAND, &s.inv.offhand) };
    let m = crate::game::inventory::inventory_content(w, sl, t);
    s.queue(m);
    s.events.push(Event::Equipment);
    true
}

/// PLAYER_ACTION 6（使うのをやめた）・持ち替え
pub(crate) fn release(st: &mut State, s: &mut Session, shared: &Shared) {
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
pub(crate) fn tick(s: &mut Session, shared: &Shared) -> Resend {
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
    w.varint(s.runtime_id as i32).varint(2);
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
        w.varint(r.rid as i32).u8(9).varint(OPT_UINT).varint(rid as i32 + 1).u8(0xff);
        out.push(w);
    }
    out
}

/// EntityDataSerializers の OPTIONAL_UNSIGNED_INT の番号（26.3。meta.rs の PARTICLES 17・VILLAGER 18 の次、POSE 20 の前）
const OPT_UINT: i32 = 19;
