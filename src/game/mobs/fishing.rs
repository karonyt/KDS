//! 釣り: 釣り竿を使うと浮き（minecraft:fishing_hook、メタデータ 5 = 持ち主）を投げ、もう一度使うと巻き取る。
//! 動き・待ち時間は Java の FishingHook にそろえる（統合版の BDS も同じ流れ）:
//! - 投げる速さ 0.6・重さ 0.03・空気 0.92 倍。水に入ると浮かぶ。地面に着くとそこで止まる。生き物に当たるとそれに付く。
//! - 水の上: 待つ 100〜600 tick（入れ食い 1 段で −100）→ 魚が寄る 20〜80 tick → かかる（ActorEvent 13・11・14、浮きが沈む）20〜40 tick。
//!   雨の空の下では 1/4 で 2 倍速、空が見えなければ 1/2 で止まる。
//! - かかっている間に巻くと、ドロップ表 gameplay/fishing（ジャングルは jungle_fishing）を宝釣りの幸運で振り、物が持ち主へ飛ぶ・経験値 1〜6・耐久 1。
//!   生き物に付いていれば引き寄せて耐久 5、地面なら耐久 2、何もなければ 0。
//! - 持ち替え・竿が無くなる・32 ブロックより離れる・死ぬ・次元を変えると消える。
//!
//! 軽さ: 浮きがある間だけ動かす（無ければ何もしない）。位置は動いたときだけ 2 tick に 1 回送る。

use super::*;
use crate::game::enchant;
use crate::game::inventory as inv;
use crate::game::survival;
use crate::script::kevents::{self as kev, K};
use serde_json::{json, Value as J};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Flying,
    /// 水に浮かんでいる
    Bobbing,
    /// 地面に止まった
    Ground,
    /// 生き物に付いた
    HookedMob(u64),
    HookedPlayer(ConnId),
}

pub struct Hook {
    pub rid: u64,
    pub owner: ConnId,
    owner_rid: u64,
    pub pos: [f32; 3],
    vel: [f32; 3],
    pub state: State,
    pub dim: i32,
    /// 投げた竿の場所（持ち替えたら消える）
    slot: u8,
    age: u32,
    viewers: HashSet<ConnId>,
    sent: [f32; 3],
    /// 入れ食い・宝釣りのレベル、ジャングルで投げた
    lure: i32,
    luck: i32,
    jungle: bool,
    /// 待つ・寄る・かかっている残り tick
    until_lured: i32,
    until_hooked: i32,
    nibble: i32,
    /// 寄ってくる魚のいる向き（度。Java の FishingHook.fishAngle）
    fish_angle: f32,
    /// この tick の、浮きのまわりの水の動き（Java の人に見せる: java/ents.rs）
    pub(crate) stir: Option<Stir>,
}

/// 浮きのまわりの水の動き。Java はサーバーが粒を送る（26.3 の FishingHook.catchingFish を javap で確かめた）。統合版は ActorEvent 11 を
/// 受けたクライアントが泡を描く
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Stir {
    /// 寄ってくる魚: 水面の所・浮きから見た向き（sin・cos）・泡も出すか
    Fish([f32; 3], [f32; 2], bool),
    /// 魚を待つ間のしぶき: 水面の所・粒の数
    Splash([f32; 3], i32),
}

/// 待つ間のしぶきの出やすさ（残り 60 tick から増える）
fn splash_odds(left: i32) -> f32 {
    0.15 + match left {
        ..20 => (20 - left) as f32 * 0.05,
        20..40 => (40 - left) as f32 * 0.02,
        40..60 => (60 - left) as f32 * 0.01,
        _ => 0.0,
    }
}

fn add_packet(h: &Hook) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(h.rid as i64).varu64(h.rid).string("minecraft:fishing_hook");
        w.vec3(h.pos).vec3(h.vel).f32(0.0).f32(0.0).f32(0.0).f32(0.0);
        w.varu32(0);
        let ty = |w: &mut Writer, key: u32, ty: u32| {
            w.varu32(key).varu32(ty).u8(ty as u8);
        };
        w.varu32(4);
        ty(w, 0, 7);
        w.vari64((1 << 48) | (1 << 49));
        // 持ち主（糸がその人の竿から伸びる）
        ty(w, 5, 7);
        w.vari64(h.owner_rid as i64);
        ty(w, 53, 3);
        w.f32(0.15);
        ty(w, 54, 3);
        w.f32(0.15);
        w.varu32(0).varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// 浮きが生き物に当たる広さ（相手の箱をこれだけ広げる）
const HOOK_MARGIN: f32 = 0.3;

/// 巻いて引き寄せる速さ: 持ち主の体の中ほど（足 + 1.62 + 0.9）から相手の位置（人は目の高さ・モブは足）までの差 × 0.1 と、上へ √(その長さ) × 0.08。
/// BDS 1.26.70.3（12/25 par/bp/KaroRod1）: 6 ブロック先の人 (0, .152314, −.6)・8.069 ブロック先の人 (0, .162085, −.806902)・
/// 前に測った 7.1 ブロック先の地面の豚 上へ .32（次の tick は .24・.15）が、3 つともこの式で合う。前は上へいつも .32 で、人は本家の倍くらい浮いていた
fn pull_speed(owner_feet: [f32; 3], target: [f32; 3]) -> [f32; 3] {
    let v = [(owner_feet[0] - target[0]) * 0.1, (owner_feet[1] + 1.62 + 0.9 - target[1]) * 0.1, (owner_feet[2] - target[2]) * 0.1];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0], v[1] + l.sqrt() * 0.08, v[2]]
}

/// 浮きが当たった人 p が赤くなって吹き飛ぶか。PvP が切れている相手・クリエイティブの相手は、浮きが掛かるだけ
/// （BDS 1.26.70.3・12/25 par/bp/KaroRod1: gamerule pvp false とクリエイティブは傷 0 回・動かない。巻けばどちらも引かれる。#1639）
fn strikes(shared: &Shared, sessions: &HashMap<ConnId, Session>, owner: ConnId, p: ConnId) -> bool {
    let (Some(o), Some(t)) = (sessions.get(&owner), sessions.get(&p)) else { return false };
    matches!(t.game_mode, 0 | 2) && (owner == p || crate::game::combat::pvp_allowed_by(shared, o, t, "projectile"))
}

/// KARO_ROD_PASS_PLAYERS=1（server.properties の rod-pass-players）の鯖では、吹き飛ばせない相手を浮きがすり抜ける（矢・雪玉と同じ。掛からないので引けない）
fn pass_players() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("KARO_ROD_PASS_PLAYERS").is_ok_and(|v| v == "1" || v == "true"))
}

/// 浮きがひっかけた相手（SetActorData の 6 = 相手の id。BDS 1.26.70.3 は当たった tick に送る。糸が相手につながって見える）
fn hooked_data(hook: u64, target: i64) -> Vec<u8> {
    packet(crate::proto::packets::id5::SET_ACTOR_DATA, |w| {
        w.varu64(hook);
        w.varu32(1);
        w.varu32(6).varu32(7).u8(7).vari64(target);
        w.varu32(0).varu32(0);
        w.varu64(0);
    })
}

/// 巻いて引き寄せられるか。BDS 1.26.70.3 で測った（12/21 #1576。ゲートと同じ部品の独自モブで 1 つずつ外して比べた）:
/// - knockback_resistance が 1 以上（10000・{"value": 1.0}）なら、浮きが付いても巻いて動かない
/// - damage_sensor の `{"on_damage": {}, "deals_damage": false}`（条件なしで止める）があっても動かない
/// - どちらも無い独自モブ（physics・movement だけ）は、バニラのブタと同じく上へ浮いて引かれる
/// 1 より小さい吹き飛びにくさで弱くなるかは測っていない（そのまま引く）
fn can_pull(mb: &Mob) -> bool {
    let d = mb.def();
    super::more2::kb_resist(mb).unwrap_or(d.kb_resist) < 1.0 && !super::custom::sensor_blocks(d, "projectile")
}

fn is_rod(shared: &Shared, st: Option<&Stack>) -> bool {
    st.is_some_and(|s| shared.tables.name(s.id) == "minecraft:fishing_rod")
}

/// その人の浮き
pub fn hook_of(m: &Mobs, id: ConnId) -> Option<u64> {
    m.hooks.values().find(|h| h.owner == id).map(|h| h.rid)
}

/// 釣り竿を使った（何もない所へ。ブロックへ使っても同じ）: 浮きが無ければ投げ、あれば巻き取る。
pub fn use_rod(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox, rng: &mut Rng) {
    let Some(s) = sessions.get(&id) else { return };
    if s.dead || s.game_mode == 6 || !is_rod(shared, s.inv.held()) {
        return;
    }
    if let Some(rid) = hook_of(&ents.mobs, id) {
        reel(ents, sessions, shared, rid, out, rng);
        return;
    }
    let rod = s.inv.held().cloned().unwrap();
    let (yaw, pitch) = (s.yaw.to_radians(), s.pitch.to_radians());
    // BDS 1.26.70.3 で tick ごとの位置を測った（向き 4 通り。ばらつきは無い）:
    // 出る所は足元 +1.32 の、向いている方へ 0.15。AddActor の速さは 向き × 1.3。
    // 実際の動きは 1 tick め (速さ×2 − 縦 0.08)×0.92、2 tick めから (前の動き×0.99 − 縦 0.18)×0.92（tick の Flying）。
    // 12/10 までは Java の数字（速さ 0.6・重さ 0.03）で、統合版よりずっと手前に落ちていた。
    let _ = &rng;
    let v = [-yaw.sin() * pitch.cos() * 1.3, -pitch.sin() * 1.3, yaw.cos() * pitch.cos() * 1.3];
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0] - yaw.sin() * 0.15, eye[1] - 0.3, eye[2] + yaw.cos() * 0.15];
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions
        .iter()
        // 投げた本人はいつも入れる（Java の人は wants_chunk が false。入れないと自分の浮きの「かかった」が届かず巻けない）
        .filter(|&(&i, o)| o.state == crate::game::session::State::InGame && o.dim == s.dim && (i == id || o.wants_chunk((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4)))
        .map(|(&i, _)| i)
        .collect();
    let jungle = super::spawn::biome_tags_at(shared, [from[0].floor() as i32, from[1].floor() as i32, from[2].floor() as i32]).is_some_and(|t| t.iter().any(|x| x == "jungle"));
    let h = Hook {
        rid,
        owner: id,
        owner_rid: s.runtime_id,
        pos: from,
        vel: v,
        state: State::Flying,
        dim: s.dim,
        slot: s.inv.held_slot,
        age: 0,
        viewers,
        sent: from,
        lure: enchant::level(&rod, 24),
        luck: enchant::level(&rod, 23),
        jungle,
        until_lured: 0,
        until_hooked: 0,
        nibble: 0,
        fish_angle: 0.0,
        stir: None,
    };
    send_to(out, &h.viewers, &add_packet(&h));
    // 音は 2 つ（どちらも浮きの種類つき）: disappeared は 0.9 上・throw は出た所
    send_to(out, &h.viewers, &mob_sound("disappeared", [from[0], from[1] + 0.9, from[2]], "minecraft:fishing_hook"));
    send_to(out, &h.viewers, &mob_sound("throw", from, "minecraft:fishing_hook"));
    let mut h = h;
    h.vel = [v[0] * 2.0 * 0.92, (v[1] * 2.0 - 0.08) * 0.92, v[2] * 2.0 * 0.92];
    if dbg() {
        eprintln!("釣り: {} が投げた rid={rid} 入れ食い {} 宝釣り {} ジャングル {jungle}", s.identity.display_name, h.lure, h.luck);
    }
    script_cast(s, rid, h.dim, from);
    let dim = h.dim;
    ents.mobs.hooks.insert(rid, h);
    // スクリプトの entitySpawn（BDS は浮きでも出す。MakeCountry の特殊釣りは、ここで浮きの持ち主を覚える。#1602）
    crate::script::events::other_spawned(rid, "minecraft:fishing_hook", from, dim);
}

/// 巻き取る（浮きを消し、かかっていれば釣れる）
fn reel(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, rid: u64, out: &mut Outbox, rng: &mut Rng) {
    let Some(h) = ents.mobs.hooks.remove(&rid) else { return };
    send_to(out, &h.viewers, &pk::remove_actor(rid as i64));
    reel_hook(ents, sessions, shared, &h, out, rng);
    // スクリプトの entityRemove（before・after）。釣れた物（entitySpawn）より後: 釣れた物は浮きの所に出て持ち主へ飛ぶ
    // （https://minecraft.wiki/w/Fishing の Catching fish）。Java の FishingHook.retrieve も物を出してから浮きを消す（BDS の順は未確認。
    // MakeCountry はどちらの順でも拾える）。
    // MakeCountry の特殊釣りは、消えた浮きの近く（5 ブロック）に出た物を釣果として差し替える（#1602）
    crate::script::events::hook_gone(h.rid, h.pos, h.dim);
}

fn reel_hook(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, h: &Hook, out: &mut Outbox, rng: &mut Rng) {
    let Some(s) = sessions.get(&h.owner) else { return };
    let owner_pos = [s.position[0], s.position[1] - 1.62, s.position[2]];
    let mut wear = 0;
    // 生き物を引き寄せる前に、スクリプト（karo.beforeEvents.fishCatch。物は無く hookedEntity）。取り消したら引き寄せない（耐久は減る）
    let hooked = match h.state {
        State::HookedMob(m) if script_catch_wanted() => ents.mobs.list.get(&m).map(crate::script::events::mdesc),
        State::HookedPlayer(p) if script_catch_wanted() => sessions.get(&p).map(crate::script::events::pdesc),
        _ => None,
    };
    let pull = match hooked {
        Some(j) => {
            let (mut none, mut xp) = (None, 0);
            script_catch(s, shared, h.rid, h.dim, h.pos, h.state == State::Bobbing, &mut none, &mut xp, Some(j), None)
        }
        None => true,
    };
    match h.state {
        // 生き物を巻くと耐久 3（BDS 1.26.70.3。Java は 5）
        State::HookedMob(_) | State::HookedPlayer(_) if !pull => wear = 3,
        State::HookedMob(m) => {
            // 引かれないもの（吹き飛びにくさ 1 以上・飛び道具のダメージを止める damage_sensor。#1576 のゲート）は動かさない（耐久は減る）
            if let Some(mb) = ents.mobs.list.get_mut(&m).filter(|mb| can_pull(mb)) {
                let d = pull_speed(owner_pos, mb.pos);
                mb.vel = [mb.vel[0] + d[0], d[1], mb.vel[2] + d[2]];
                mb.on_ground = false;
                let v = mb.vel;
                send_to(out, &mb.viewers, &pk::set_actor_motion(mb.rid, v, 0));
            }
            wear = 3;
        }
        State::HookedPlayer(p) => {
            if let Some(o) = sessions.get_mut(&p) {
                let v = pull_speed(owner_pos, o.position);
                let tick = o.client_tick;
                o.queue(pk::set_actor_motion(o.runtime_id, v, tick));
            }
            wear = 3;
        }
        State::Ground => wear = 2,
        State::Bobbing if h.nibble > 0 => {
            wear = 1;
            catch(ents, sessions, shared, h, owner_pos, out, rng);
        }
        _ => {}
    }
    if wear > 0 {
        wear_rod(sessions, shared, h.owner, h.slot, wear, out);
    }
}

/// 釣れた: 表を振って物を持ち主へ飛ばし、経験値を出す
fn catch(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, h: &Hook, owner_pos: [f32; 3], out: &mut Outbox, rng: &mut Rng) {
    // 統合版には幸運の効果が無いので、宝釣りのレベルだけ
    let luck = h.luck;
    let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: shared.body.difficulty(), luck };
    // 表の上の段（がらくた 10−2×幸運・宝 5+2×幸運・魚 85−幸運）をここで選び、選んだ表を振る（どの表から出たかをスクリプトへ渡すため。
    // fishing.json / jungle_fishing.json を丸ごと振るのと同じ重み）
    let w = [(10 - 2 * luck).max(0), (5 + 2 * luck).max(0), (85 - luck).max(0)];
    let mut r = rng.below((w[0] + w[1] + w[2]).max(1));
    let kind = if r < w[0] {
        "junk"
    } else {
        r -= w[0];
        if r < w[1] {
            "treasure"
        } else {
            "fish"
        }
    };
    let table = match (kind, h.jungle) {
        ("junk", true) => "loot_tables/gameplay/fishing/jungle_junk.json",
        ("fish", true) => "loot_tables/gameplay/fishing/jungle_fish.json",
        ("junk", false) => "loot_tables/gameplay/fishing/junk.json",
        ("fish", false) => "loot_tables/gameplay/fishing/fish.json",
        _ => "loot_tables/gameplay/fishing/treasure.json",
    };
    let mut drops = tables().roll(table, &ctx, &shared.tables, rng);
    let mut xp = rng.range(1, 6);
    // スクリプト（karo.beforeEvents.fishCatch）: 取り消し・物と経験値の書き換え。購読が無ければ何もしない
    if script_catch_wanted() {
        if let Some(s) = sessions.get(&h.owner) {
            let mut first = if drops.is_empty() { None } else { Some(drops.remove(0)) };
            if !script_catch(s, shared, h.rid, h.dim, h.pos, true, &mut first, &mut xp, None, Some(kind)) {
                return;
            }
            if let Some(f) = first {
                drops.insert(0, f);
            }
        }
    }
    let d = [owner_pos[0] - h.pos[0], owner_pos[1] - h.pos[1], owner_pos[2] - h.pos[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let v = [d[0] * 0.1, d[1] * 0.1 + len.sqrt() * 0.08, d[2] * 0.1];
    if dbg() {
        eprintln!("釣り: 釣れた {:?}（幸運 {luck}）", drops.iter().map(|x| (shared.tables.name(x.id).to_string(), x.count)).collect::<Vec<_>>());
    }
    for st in drops {
        ents.spawn_item(shared, sessions, out, st, h.pos, v, 0);
    }
    if xp > 0 {
        ents.orbs.spawn(shared, sessions, out, [owner_pos[0], owner_pos[1] + 0.5, owner_pos[2] + 0.5], xp, rng);
    }
}

fn wear_rod(sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, slot: u8, n: i32, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    if s.game_mode == 1 {
        return;
    }
    let Some(cur) = s.inv.main.get(slot as usize).cloned().flatten() else { return };
    if shared.tables.name(cur.id) != "minecraft:fishing_rod" {
        return;
    }
    let dur = shared.tables.info(cur.id).map(|i| i.durability).unwrap_or(0);
    if dur <= 0 {
        return;
    }
    let next = survival::damage_stack(cur, n, dur);
    let broke = next.is_none();
    s.inv.set(inv::Inv::Main, slot as usize, next);
    let sl = s.inv.main[slot as usize].clone();
    out.push(id, inv::inventory_slot(0, slot as u32, &sl, &shared.tables));
    if broke {
        let p = s.position;
        let rid = s.runtime_id;
        let held = s.inv.held().cloned();
        let hs = s.inv.held_slot;
        out.broadcast(sessions, &mob_sound("break", p, "minecraft:player"), None);
        out.broadcast(sessions, &inv::mob_equipment(rid, &held, hs, 0, &shared.tables), Some(id));
    }
}

fn remove(m: &mut Mobs, rid: u64, out: &mut Outbox) {
    if let Some(h) = m.hooks.remove(&rid) {
        send_to(out, &h.viewers, &pk::remove_actor(rid as i64));
        crate::script::events::hook_gone(h.rid, h.pos, h.dim);
    }
}

/// 毎 tick（浮きがあるときだけ）
pub(super) fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    if m.hooks.is_empty() {
        return;
    }
    let raining = shared.ws.weather.lock().map(|w| w.rain).unwrap_or(false);
    let mut gone = vec![];
    let mut events: Vec<(u64, Vec<u8>)> = vec![];
    // かかった浮き（スクリプトの karo.afterEvents.fishBite へ）
    let mut bites: Vec<(ConnId, u64, i32, [f32; 3])> = vec![];
    // 浮きが生き物に当たった（持ち主, 相手, 浮きの速さ）: 0 の傷（赤くなる）とノックバック
    let mut struck: Vec<(ConnId, State, [f32; 3])> = vec![];
    let Mobs { hooks, terrain, terrain_x, list, tick, .. } = m;
    let now = *tick;
    for h in hooks.values_mut() {
        h.age += 1;
        h.stir = None;
        // 持ち主が竿を持っていて、32 ブロック以内か
        let owner = sessions.get(&h.owner).filter(|s| s.state == crate::game::session::State::InGame && !s.dead && s.dim == h.dim);
        let ok = owner.is_some_and(|s| {
            let d2: f32 = (0..3).map(|i| (s.position[i] - h.pos[i]).powi(2)).sum();
            s.inv.held_slot == h.slot && is_rod(shared, s.inv.held()) && d2 <= 32.0 * 32.0
        });
        let _dim = crate::game::dim::enter(h.dim);
        if !ok || crate::world::terrain_gen::in_void(h.pos[1]) || (h.state == State::Ground && h.age > 1200) {
            gone.push(h.rid);
            continue;
        }
        let terrain = if h.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(h.dim).max(1) - 1] };
        match h.state {
            State::HookedMob(r) => {
                match list.get(&r).filter(|mb| mb.dead.is_none()) {
                    Some(mb) => h.pos = [mb.pos[0], mb.pos[1] + mb.size().1 * 0.8, mb.pos[2]],
                    None => {
                        h.state = State::Flying;
                        h.vel = [0.0; 3];
                    }
                }
            }
            State::HookedPlayer(p) => match sessions.get(&p).filter(|s| !s.dead && s.dim == h.dim) {
                Some(s) => h.pos = [s.position[0], s.position[1] - 1.62 + 1.8 * 0.8, s.position[2]],
                None => {
                    h.state = State::Flying;
                    h.vel = [0.0; 3];
                }
            },
            State::Ground => {
                // 1 tick めに着いた浮きも、2 tick めに reappeared（BDS 1.26.70.3）
                if h.age == 2 {
                    events.push((h.rid, mob_sound("reappeared", [h.pos[0], h.pos[1] + 0.075, h.pos[2]], "minecraft:fishing_hook")));
                }
                // 下が無くなったらまた落ちる
                let b = [h.pos[0].floor() as i32, (h.pos[1] - 0.1).floor() as i32, h.pos[2].floor() as i32];
                if terrain.boxes(shared, b).is_empty() {
                    h.state = State::Flying;
                }
            }
            State::Flying => {
                let speed = (h.vel[0] * h.vel[0] + h.vel[1] * h.vel[1] + h.vel[2] * h.vel[2]).sqrt();
                let steps = (speed / 0.1).ceil().max(1.0) as i32;
                let mut stop: Option<([f32; 3], State)> = None;
                'walk: for i in 1..=steps {
                    let k = i as f32 / steps as f32;
                    let p = [h.pos[0] + h.vel[0] * k, h.pos[1] + h.vel[1] * k, h.pos[2] + h.vel[2] * k];
                    let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
                    if terrain.is_water(shared, b) {
                        stop = Some((p, State::Bobbing));
                        break 'walk;
                    }
                    // 生き物（持ち主は投げてすぐは当たらない）
                    for (&id, s) in sessions.iter() {
                        if s.state != crate::game::session::State::InGame || s.dead || s.game_mode == 6 || s.dim != h.dim || (id == h.owner && h.age < 5) {
                            continue;
                        }
                        if pass_players() && !strikes(shared, sessions, h.owner, id) {
                            continue;
                        }
                        let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                        // 相手の箱を 0.3 広げて見る（Java の ProjectileUtil と同じ。前は 0.1 で、ひっかけにくかった）
                        if (p[0] - f[0]).abs() < 0.3 + HOOK_MARGIN && (p[2] - f[2]).abs() < 0.3 + HOOK_MARGIN && p[1] > f[1] - HOOK_MARGIN && p[1] < f[1] + 1.8 + HOOK_MARGIN {
                            stop = Some((p, State::HookedPlayer(id)));
                            break 'walk;
                        }
                    }
                    if let Some((&r, _)) = list.iter().find(|(_, mb)| {
                        let (bw, bh) = mb.size();
                        mb.dead.is_none() && mb.dim == h.dim && mb.hang.is_none() && (p[0] - mb.pos[0]).abs() < bw / 2.0 + HOOK_MARGIN && (p[2] - mb.pos[2]).abs() < bw / 2.0 + HOOK_MARGIN && p[1] > mb.pos[1] - HOOK_MARGIN && p[1] < mb.pos[1] + bh + HOOK_MARGIN
                    }) {
                        stop = Some((p, State::HookedMob(r)));
                        break 'walk;
                    }
                    for bx in terrain.clip(shared, b).iter() {
                        let l = [p[0] - b[0] as f32, p[1] - b[1] as f32, p[2] - b[2] as f32];
                        if l[0] >= bx[0] && l[0] <= bx[3] && l[1] >= bx[1] && l[1] <= bx[4] && l[2] >= bx[2] && l[2] <= bx[5] && !super::thrown::over(bx, b, h.pos, h.vel) {
                            // 止まる所 = 道すじが箱に入る点（BDS 1.26.70.3: 床なら床の高さちょうど）。
                            // 分からないときは、上から落ちたら上面に、横からなら少し手前に
                            let back = 0.15 / speed.max(0.01);
                            let mut q = [p[0] - h.vel[0] * back, p[1] - h.vel[1] * back, p[2] - h.vel[2] * back];
                            if h.vel[1] < 0.0 && l[1] - bx[4] > -0.5 {
                                q[1] = b[1] as f32 + bx[4];
                            }
                            if let Some(e) = super::thrown::entry(h.pos, h.vel, b, *bx, k) {
                                q = e;
                            }
                            if dbg() {
                                eprintln!(
                                    "釣り: 浮きが {b:?} の箱 {bx:?} に当たった（水 {}・覚え {}・ワールド {:?}・次元 {}）",
                                    terrain.is_water(shared, b),
                                    terrain.block(shared, b),
                                    shared.world().map(|w| w.block_at(b, &shared.blocks, shared.air, shared.fallback_block)),
                                    h.dim
                                );
                            }
                            stop = Some((q, State::Ground));
                            break 'walk;
                        }
                    }
                }
                match stop {
                    Some((p, st)) => {
                        if matches!(st, State::HookedMob(_) | State::HookedPlayer(_)) {
                            struck.push((h.owner, st, h.vel));
                            let target = match st {
                                State::HookedMob(r) => r as i64,
                                State::HookedPlayer(p) => sessions.get(&p).map(|s| s.runtime_id as i64).unwrap_or(-1),
                                _ => -1,
                            };
                            events.push((h.rid, hooked_data(h.rid, target)));
                        }
                        h.pos = p;
                        h.state = st;
                        h.vel = if st == State::Bobbing { [h.vel[0] * 0.3, h.vel[1] * 0.2, h.vel[2] * 0.3] } else { [0.0; 3] };
                        if dbg() {
                            eprintln!("釣り: 浮き {} が {:?} {:?}", h.rid, st, p);
                        }
                        if st == State::Bobbing {
                            events.push((h.rid, mob_sound("splash", p, "minecraft:fishing_hook")));
                        }
                        // 地面に着いた音（BDS 1.26.70.3: undefined。2 tick めなら reappeared も）
                        if st == State::Ground {
                            events.push((h.rid, mob_sound("undefined", p, "minecraft:fishing_hook")));
                        }
                        if h.age == 2 {
                            events.push((h.rid, mob_sound("reappeared", [p[0], p[1] + 0.075, p[2]], "minecraft:fishing_hook")));
                        }
                    }
                    None => {
                        h.pos = [h.pos[0] + h.vel[0], h.pos[1] + h.vel[1], h.pos[2] + h.vel[2]];
                        h.vel = [h.vel[0] * 0.99 * 0.92, (h.vel[1] * 0.99 - 0.18) * 0.92, h.vel[2] * 0.99 * 0.92];
                        if h.age == 2 {
                            events.push((h.rid, mob_sound("reappeared", [h.pos[0], h.pos[1] + 0.075, h.pos[2]], "minecraft:fishing_hook")));
                        }
                    }
                }
            }
            State::Bobbing => {
                let b = [h.pos[0].floor() as i32, h.pos[1].floor() as i32, h.pos[2].floor() as i32];
                let here = terrain.is_water(shared, b);
                let below = terrain.is_water(shared, [b[0], b[1] - 1, b[2]]);
                if !here && !below {
                    // 水が無くなった
                    h.state = State::Flying;
                } else {
                    // 水面（水の上が水でない所の 0.875）の少し下に浮かぶ
                    let top = if here && terrain.is_water(shared, [b[0], b[1] + 1, b[2]]) { b[1] as f32 + 1.875 } else if here { b[1] as f32 + 0.875 } else { b[1] as f32 - 0.125 };
                    let target = top - 0.1;
                    h.vel[1] = h.vel[1] * 0.9 + (target - h.pos[1]) * 0.08;
                    h.vel[0] *= 0.9;
                    h.vel[2] *= 0.9;
                    // 横に動いて壁に入らないように
                    let nx = [(h.pos[0] + h.vel[0]).floor() as i32, b[1], (h.pos[2] + h.vel[2]).floor() as i32];
                    if !terrain.boxes(shared, nx).is_empty() && !terrain.is_water(shared, nx) {
                        h.vel[0] = 0.0;
                        h.vel[2] = 0.0;
                    }
                    h.pos = [h.pos[0] + h.vel[0], h.pos[1] + h.vel[1], h.pos[2] + h.vel[2]];
                    // 魚を待つ（Java の catchingFish）
                    let sky = terrain.sky_top(shared, b[0], b[2]) <= b[1] + 1;
                    let mut k = 1;
                    if raining && sky && rng.f32() < 0.25 {
                        k = 2;
                    }
                    if !sky && rng.f32() < 0.5 {
                        k -= 1;
                    }
                    if h.nibble > 0 {
                        h.nibble -= 1;
                        if h.nibble <= 0 {
                            h.until_lured = 0;
                            h.until_hooked = 0;
                        }
                    } else if h.until_hooked > 0 {
                        h.until_hooked -= k;
                        if h.until_hooked > 0 {
                            // 魚が寄ってくる泡（ときどき）
                            if rng.below(4) == 0 {
                                events.push((h.rid, pk::actor_event(h.rid, 11, 0)));
                            }
                            // Java の人には、残りの tick の 1/10 の遠さから、ふらつきながら浮きへ近づく魚の航跡を見せる
                            h.fish_angle += (rng.f32() - rng.f32()) * 9.188;
                            let (sin, cos) = h.fish_angle.to_radians().sin_cos();
                            let far = h.until_hooked as f32 * 0.1;
                            let at = [h.pos[0] + sin * far, b[1] as f32 + 1.0, h.pos[2] + cos * far];
                            if terrain.is_water(shared, [at[0].floor() as i32, b[1], at[2].floor() as i32]) {
                                h.stir = Some(Stir::Fish(at, [sin, cos], rng.f32() < 0.15));
                            }
                        } else {
                            // かかった: 浮きが沈み、泡としぶき
                            h.vel[1] -= 0.4 * (0.6 + rng.f32() * 0.4);
                            h.nibble = rng.range(20, 40);
                            events.push((h.rid, pk::actor_event(h.rid, 13, 0)));
                            events.push((h.rid, pk::actor_event(h.rid, 11, 0)));
                            events.push((h.rid, pk::actor_event(h.rid, 14, 0)));
                            events.push((h.rid, mob_sound("splash", h.pos, "minecraft:fishing_hook")));
                            bites.push((h.owner, h.rid, h.dim, h.pos));
                            if dbg() {
                                eprintln!("釣り: 浮き {} にかかった（{} tick）", h.rid, h.nibble);
                            }
                        }
                    } else if h.until_lured > 0 {
                        h.until_lured -= k;
                        if rng.f32() < splash_odds(h.until_lured) {
                            let (sin, cos) = (rng.f32() * std::f32::consts::TAU).sin_cos();
                            let far = 2.5 + rng.f32() * 3.5;
                            let at = [h.pos[0] + sin * far, b[1] as f32 + 1.0, h.pos[2] + cos * far];
                            if terrain.is_water(shared, [at[0].floor() as i32, b[1], at[2].floor() as i32]) {
                                h.stir = Some(Stir::Splash(at, 2 + rng.below(2)));
                            }
                        }
                        if h.until_lured <= 0 {
                            h.fish_angle = rng.f32() * 360.0;
                            h.until_hooked = rng.range(20, 80);
                        }
                    } else {
                        h.until_lured = (rng.range(100, 600) - h.lure * 100).max(1); // オーバーエンチャントで 0 以下になると餌に寄らず止まる
                    }
                }
            }
        }
        // 位置を送る（動いたときだけ・2 tick に 1 回）
        if (now + h.rid) % 2 == 0 {
            let moved: f32 = (0..3).map(|i| (h.pos[i] - h.sent[i]).powi(2)).sum();
            if moved > 0.0004 {
                h.sent = h.pos;
                events.push((h.rid, crate::proto::packets_cmd::move_actor_absolute(h.rid, h.pos, 0)));
            }
        }
    }
    for (rid, p) in events {
        if let Some(h) = m.hooks.get(&rid) {
            send_to(out, &h.viewers, &p);
        }
    }
    // ひっかけた相手: 傷 0 で赤くなって吹き飛ぶ（Java の FishingHook.onHitEntity は hurt(0)。統合版も同じく赤くなる）
    for (owner, st, v) in struck {
        let l = (v[0] * v[0] + v[2] * v[2]).sqrt().max(1e-3);
        match st {
            State::HookedMob(r) => {
                // damage_sensor で飛び道具のダメージを止めるもの（#1576 のゲート）は、BDS 1.26.70.3 では当たっても飛ばない（12/21 測った）
                if let Some(mb) = m.list.get_mut(&r).filter(|mb| !super::custom::sensor_blocks(mb.def(), "projectile")) {
                    let hit = crate::game::mobs::Hit { player: Some((owner, 0)), fire: false, from: Some([mb.pos[0] - v[0] / l, mb.pos[1], mb.pos[2] - v[2] / l]), kb: 0.0, cause: "projectile" };
                    mb.flinch(&hit, out);
                }
            }
            State::HookedPlayer(p) if strikes(shared, sessions, owner, p) => {
                let name = sessions.get(&owner).map(|s| s.identity.display_name.clone());
                if let Some(s) = sessions.get_mut(&p) {
                    let src = crate::game::survival::Source { key: "death.attack.thrown", armour: true, resistance: true, fire: false, attacker: name };
                    // アドオンが断った傷・傷を受けない人は、赤くも飛びもしない（12/25 #1639。浮きは掛かったまま＝本家と同じ）
                    if crate::game::survival::hurt(s, shared, 0.0001, src) > 0.0 {
                        let pkt = pk::set_actor_motion(s.runtime_id, [v[0] / l * 0.4, 0.4, v[2] / l * 0.4], 0);
                        out.broadcast(sessions, &pkt, None);
                    }
                }
            }
            _ => {}
        }
    }
    for (owner, rid, dim, at) in bites {
        if let Some(s) = sessions.get(&owner) {
            script_bite(s, rid, dim, at);
        }
    }
    for rid in gone {
        if dbg() {
            eprintln!("釣り: 浮き {rid} が消えた（持ち替え・離れた・竿が無い）");
        }
        remove(m, rid, out);
    }
}

// ---- karo だけのスクリプトのイベント（karo.afterEvents.fishCast・fishBite・karo.beforeEvents / afterEvents.fishCatch）----
// 番号と入口は src/script/kevents.rs（K::FISH_*）、JS の組み立ては js/api/99-karo.js。購読が無ければ JSON も作らない。

/// `w`: 浮きが水に浮いているか（State::Bobbing。JS の isInWater）。物が釣れるのは浮いているときだけ
fn fish_json(s: &Session, hook: u64, dim: i32, at: [f32; 3], w: bool) -> J {
    json!({ "player": crate::script::events::pdesc(s), "hook": { "id": hook.to_string(), "p": 0, "t": "minecraft:fishing_hook", "l": at, "d": dim }, "d": dim, "l": at, "w": w })
}

/// 投げた
fn script_cast(s: &Session, hook: u64, dim: i32, at: [f32; 3]) {
    if kev::wants(K::FISH_CAST) {
        kev::after(K::FISH_CAST, fish_json(s, hook, dim, at, false));
    }
}

/// かかった（浮きが沈んだ）
fn script_bite(s: &Session, hook: u64, dim: i32, at: [f32; 3]) {
    if kev::wants(K::FISH_BITE) {
        kev::after(K::FISH_BITE, fish_json(s, hook, dim, at, true));
    }
}

fn script_catch_wanted() -> bool {
    kev::wants_any(&[K::FISH_CATCH_B, K::FISH_CATCH])
}

/// 釣り上げる前と後。`item`・`xp` は before で書き換えられる。取り消されたら false（何も渡さない）。
/// `hooked` は引き寄せる生き物（物は無し）、`table` は fish・junk・treasure
#[allow(clippy::too_many_arguments)]
fn script_catch(s: &Session, shared: &Shared, hook: u64, dim: i32, at: [f32; 3], in_water: bool, item: &mut Option<Stack>, xp: &mut i32, hooked: Option<J>, table: Option<&str>) -> bool {
    let mut j = fish_json(s, hook, dim, at, in_water);
    j["item"] = crate::script::events::idesc(shared, item.as_ref());
    j["xp"] = json!(*xp);
    j["hooked"] = hooked.unwrap_or(J::Null);
    j["table"] = table.map(|t| json!(t)).unwrap_or(J::Null);
    if kev::wants(K::FISH_CATCH_B) {
        let r = kev::before(K::FISH_CATCH_B, j.clone());
        if kev::cancelled(&r) {
            return false;
        }
        if let Some(r) = r {
            // 書き換えた物（K_WB が a.item を置く。null は物なし）
            if let Some(v) = r.get("item") {
                if *v != j["item"] {
                    *item = if v.is_null() { None } else { crate::script::host::events::item_from(&shared.tables, v) };
                    j["item"] = crate::script::events::idesc(shared, item.as_ref());
                }
            }
            if let Some(x) = r["xp"].as_i64() {
                *xp = x.clamp(0, 1 << 20) as i32;
                j["xp"] = json!(*xp);
            }
        }
    }
    if kev::wants(K::FISH_CATCH) {
        kev::after(K::FISH_CATCH, j);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::items::Tables;

    /// 釣りの表: 古い名前（fish・clownfish・waterlily・dye）も今の物になる・宝釣り III で宝が増える・宝の弓/本はエンチャント付き
    /// 巻いて引く速さ（BDS 1.26.70.3 の SetActorMotion と同じ数）
    #[test]
    fn pull_as_bds() {
        let near = |a: [f32; 3], b: [f32; 3], e: f32| assert!((0..3).all(|i| (a[i] - b[i]).abs() < e), "{a:?} {b:?}");
        near(pull_speed([5.5, 100.0, 0.5], [5.5, 101.62, 6.5]), [0.0, 0.152_313_56, -0.6], 1e-5);
        near(pull_speed([5.5, 100.0, 0.5], [5.5, 101.62, 8.569_016]), [0.0, 0.162_084_79, -0.806_901_6], 1e-5);
        near(pull_speed([0.0, 0.0, 0.0], [0.0, 0.0, 7.1]), [0.0, 0.32, -0.71], 0.003);
    }

    #[test]
    fn fishing_loot() {
        let t = Tables::load(&crate::data::vanilla_items());
        let mut rng = Rng::seeded(7);
        let treasure = ["minecraft:nautilus_shell", "minecraft:name_tag", "minecraft:saddle", "minecraft:bow", "minecraft:enchanted_book"];
        let mut count = |luck: i32| {
            let (mut tr, mut cod, mut ench) = (0, 0, 0);
            for _ in 0..4000 {
                let ctx = defs::LootCtx { killed_by_player: true, looting: 0, on_fire: false, color: 0, difficulty: 2, luck };
                let d = tables().roll("loot_tables/gameplay/fishing.json", &ctx, &t, &mut rng);
                assert_eq!(d.len(), 1, "1 回に 1 つ");
                let n = t.name(d[0].id);
                if n == "minecraft:cod" {
                    cod += 1;
                }
                if treasure.contains(&n) || (n == "minecraft:fishing_rod" && !enchant::list(&d[0]).is_empty()) {
                    tr += 1;
                }
                if matches!(n, "minecraft:bow" | "minecraft:enchanted_book") && !enchant::list(&d[0]).is_empty() {
                    ench += 1;
                }
            }
            (tr, cod, ench)
        };
        let (tr0, cod0, ench0) = count(0);
        let (tr3, _, _) = count(3);
        // 宝は 5%（幸運 0）→ 11/97 ≒ 11%（幸運 3）
        assert!(cod0 > 1500, "鱈 {cod0}");
        assert!((120..300).contains(&tr0), "宝 {tr0}");
        assert!(tr3 > tr0 + 150, "宝釣り {tr0} → {tr3}");
        assert!(ench0 > 0);
    }
}

impl Hook {
    /// 速さ（スクリプトの getVelocity）
    pub fn velocity(&self) -> [f32; 3] {
        self.vel
    }
}
