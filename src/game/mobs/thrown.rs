//! 投げる物: 雪玉・卵・エンダーパール・スプラッシュ/残留ポーション（残留は雲 cloud.rs）・経験値の瓶・ウィンドチャージ。
//! 速さ・重さは BDS 1.26.66 の vanilla の定義（entities/*.json の minecraft:projectile）: 雪玉・卵 1.5 で重さ 0.03、
//! パール 1.5 で 0.025（inertia 1 = 遅くならない）、ポーション・経験値の瓶 0.5 で 0.05、ウィンドチャージ 1.5 で重さなし（inertia 1）。ほかは空気で 0.99 倍。
//! 送り方も BDS と同じ: AddActor は見えない印（5）つきで出し、次の tick から見せて（14・34）、飛んでいる間は毎 tick 位置と向きを
//! MoveActorDelta で送る（送らないとクライアントは投げた所＝目の前に止めたまま描き、見えなかった。12/7 実機）。

use super::*;
use crate::game::effects;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Snowball,
    /// 卵（0 = ふつう・1 = 茶色・2 = 青。当たったときの粒の絵）
    Egg(u8),
    Pearl,
    /// ポーション（meta・残留か）
    Potion(u32, bool),
    XpBottle,
    /// 氷の玉（1.26.70。フロストバイトが投げる・人も投げられる）
    IceBall,
    /// 風のチャージ（true = ブリーズの）
    WindCharge(bool),
}

impl Kind {
    pub fn of(name: &str, meta: u32) -> Option<Kind> {
        Some(match name {
            "minecraft:snowball" => Kind::Snowball,
            "minecraft:ice_ball" => Kind::IceBall,
            "minecraft:egg" => Kind::Egg(0),
            "minecraft:brown_egg" => Kind::Egg(1),
            "minecraft:blue_egg" => Kind::Egg(2),
            "minecraft:ender_pearl" => Kind::Pearl,
            "minecraft:splash_potion" => Kind::Potion(meta, false),
            "minecraft:lingering_potion" => Kind::Potion(meta, true),
            "minecraft:experience_bottle" => Kind::XpBottle,
            "minecraft:wind_charge" => Kind::WindCharge(false),
            _ => return None,
        })
    }
    pub(crate) fn entity(self) -> &'static str {
        match self {
            Kind::Snowball => "minecraft:snowball",
            Kind::IceBall => "minecraft:ice_ball",
            Kind::Egg(_) => "minecraft:egg",
            Kind::Pearl => "minecraft:ender_pearl",
            Kind::Potion(_, false) => "minecraft:splash_potion",
            Kind::Potion(_, true) => "minecraft:lingering_potion",
            Kind::XpBottle => "minecraft:xp_bottle",
            Kind::WindCharge(false) => "minecraft:wind_charge_projectile",
            Kind::WindCharge(true) => "minecraft:breeze_wind_charge_projectile",
        }
    }
    /// 投げた・撃ったときの entitySpawn の cause。卵だけ Event（BDS 1.26.70.3 12/23・bp/OpTu・OpVb: 人もディスペンサーも。
    /// spawnEntity と /summon の卵は Spawned = OpVd）
    fn shot_cause(self) -> &'static str {
        if matches!(self, Kind::Egg(_)) { "Event" } else { "Spawned" }
    }
    /// 高さの半分（音の位置。collision_box の height 0.25・ウィンドチャージ 0.3125）
    fn half(self) -> f32 {
        if matches!(self, Kind::WindCharge(_)) {
            0.15625
        } else {
            0.125
        }
    }
    /// (投げる速さ power, 重さ gravity, 上向きに足す角度 angle_offset)
    pub(crate) fn physics(self) -> (f32, f32, f32) {
        match self {
            // 氷の玉: bp の ice_ball.json（power 1.5・gravity 0.03）
            Kind::Snowball | Kind::IceBall | Kind::Egg(_) => (1.5, 0.03, 0.0),
            Kind::Pearl => (1.5, 0.025, 0.0),
            Kind::Potion(..) | Kind::XpBottle => (0.5, 0.05, -20.0),
            // 風のチャージ: 重さなし（projectile の power 1.5・ブリーズは 0.7）
            Kind::WindCharge(false) => (1.5, 0.0, 0.0),
            Kind::WindCharge(true) => (0.7, 0.0, 0.0),
        }
    }
    /// 空気での遅くなり方（inertia。既定 0.99、パール・ウィンドチャージは 1）
    fn inertia(self) -> f32 {
        match self {
            Kind::Pearl | Kind::WindCharge(_) => 1.0,
            _ => 0.99,
        }
    }
    /// 当たり判定の大きさ（collision_box。ウィンドチャージ 0.3125・ほか 0.25）
    fn size(self) -> f32 {
        if matches!(self, Kind::WindCharge(_)) { 0.3125 } else { 0.25 }
    }
    /// 印（48 当たり判定・49 重力。残留ポーションは 47、経験値の瓶は 52 も。BDS と同じ）
    fn flags(self) -> i64 {
        let mut f = (1i64 << 48) | (1 << 49);
        if matches!(self, Kind::Potion(_, true)) {
            f |= 1 << 47;
        }
        if self == Kind::XpBottle {
            f |= 1 << 52;
        }
        f
    }
}

/// 飛ぶ向き（pitch, yaw 度）。BDS の投げ物は上向きの pitch が +、yaw = atan2(x, z)（プレイヤーの向きと符号が逆）
fn rot_of(v: [f32; 3]) -> [f32; 2] {
    let h = (v[0] * v[0] + v[2] * v[2]).sqrt();
    if h * h + v[1] * v[1] < 1e-10 {
        return [0.0, 0.0];
    }
    [v[1].atan2(h).to_degrees(), v[0].atan2(v[2]).to_degrees()]
}

fn byte_angle(a: f32) -> u8 {
    ((a.rem_euclid(360.0)) / 360.0 * 256.0) as i32 as u8
}

#[derive(Clone)]
pub struct Thrown {
    pub rid: u64,
    pub kind: Kind,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub owner: ConnId,
    owner_rid: u64,
    age: u32,
    viewers: HashSet<ConnId>,
    /// 次元
    pub dim: i32,
    /// 最後に送った位置・向き（MoveActorDelta は変わった所だけ）
    sent_pos: [f32; 3],
    sent_rot: [u8; 2],
    /// 前の本体から引き継いだ: あと何 tick 投げた人が戻るのを待つか（あとから入ってくる人にも見せる）
    resumed: Option<u32>,
}

impl Thrown {
    /// 投げた者を変える（人なら (接続, runtime id)、モブなら (NO_OWNER, 番号)、無しなら None）
    pub(super) fn set_owner(&mut self, by: Option<(ConnId, u64)>) {
        (self.owner, self.owner_rid) = by.unwrap_or((NO_OWNER, u64::MAX));
    }
    fn new(rid: u64, kind: Kind, pos: [f32; 3], vel: [f32; 3], owner: ConnId, owner_rid: u64, viewers: HashSet<ConnId>, dim: i32) -> Thrown {
        let r = rot_of(vel);
        Thrown { rid, kind, pos, vel, owner, owner_rid, age: 0, viewers, dim, sent_pos: pos, sent_rot: [byte_angle(r[0]), byte_angle(r[1])], resumed: None }
    }

    /// MoveActorDelta（111。BDS と同じく変わった所だけ・頭の向きは 0 のまま）。何も変わっていなければ None
    fn delta(&mut self) -> Option<Vec<u8>> {
        let r = rot_of(self.vel);
        let rot = [byte_angle(r[0]), byte_angle(r[1])];
        let pch = [0, 1, 2].map(|i| (self.pos[i] - self.sent_pos[i]).abs() > 1e-4);
        let rch = [rot[0] != self.sent_rot[0], rot[1] != self.sent_rot[1]];
        if !pch.iter().any(|&b| b) && !rch.iter().any(|&b| b) {
            return None;
        }
        let p = packet(111, |w| {
            w.varu64(self.rid);
            for i in 0..3 {
                w.bool(pch[i]);
                if pch[i] {
                    w.f32(self.pos[i]);
                }
            }
            for i in 0..2 {
                w.bool(rch[i]);
                if rch[i] {
                    w.u8(rot[i]);
                }
            }
            w.bool(false); // 頭の向き
            w.bool(false).bool(false).bool(false).bool(false).varu64(pch.iter().any(|&b| b) as u64);
        });
        for i in 0..3 {
            if pch[i] {
                self.sent_pos[i] = self.pos[i];
            }
        }
        self.sent_rot = rot;
        Some(p)
    }

    /// SetActorData（39）: 印だけ
    fn flags_packet(&self, flags: i64) -> Vec<u8> {
        packet(39, |w| {
            w.varu64(self.rid).varu32(1).varu32(0).varu32(7).u8(7).vari64(flags);
            w.varu32(0).varu32(0);
            w.varu64(0);
        })
    }
}

/// AddActor（BDS と同じく、はじめの 1 tick は見えない印 5 をつける。次の tick で見せる）
fn add_packet(t: &Thrown) -> Vec<u8> {
    packet(13, |w| {
        w.vari64(t.rid as i64).varu64(t.rid).string(t.kind.entity());
        let r = rot_of(t.vel);
        w.vec3(t.pos).vec3(t.vel).f32(r[0]).f32(r[1]).f32(0.0).f32(0.0);
        w.varu32(0);
        let ty = |w: &mut Writer, key: u32, ty: u32| {
            w.varu32(key).varu32(ty).u8(ty as u8);
        };
        let potion = matches!(t.kind, Kind::Potion(..));
        w.varu32(8 + potion as u32);
        ty(w, 0, 7);
        w.vari64(t.kind.flags() | (1 << 5));
        ty(w, 4, 4);
        w.string("");
        ty(w, 5, 7);
        w.vari64(t.owner_rid as i64);
        ty(w, 7, 1);
        w.i16(300);
        ty(w, 38, 3);
        w.f32(1.0);
        ty(w, 42, 1);
        w.i16(300);
        let size = t.kind.size();
        ty(w, 53, 3);
        w.f32(size);
        ty(w, 54, 3);
        w.f32(size);
        if let Kind::Potion(meta, _) = t.kind {
            ty(w, 36, 1); // AuxValueData = ポーションの種類
            w.i16(meta as i16);
        }
        // 卵は minecraft:climate_variant（0 temperate・1 warm＝茶色・2 cold＝青。BDS は卵にだけ送る）
        if let Kind::Egg(v) = t.kind {
            w.varu32(1).varu32(0).vari32(v as i32);
        } else {
            w.varu32(0);
        }
        w.varu32(0);
        w.varu32(0);
        w.bool(false);
    })
}

/// 入れ替えで次の本体へ渡す形（人が投げたエンダーパールだけ。雪玉・ポーションなどは渡さない）
pub fn to_nbt(m: &Mobs) -> Vec<Compound> {
    let one = |t: &Thrown| {
        let mut c = in_flight_nbt("pearl", t.dim, t.pos, t.vel);
        c.insert("Owner", Value::Long(t.owner as i64));
        c.insert("OwnerRid", Value::Long(t.owner_rid as i64));
        c.insert("Age", Value::Int(t.age as i32));
        c
    };
    m.thrown.values().filter(|t| t.kind == Kind::Pearl && t.owner != NO_OWNER).map(one).collect()
}

/// 前の本体で飛んでいたエンダーパールを、続きから飛ばす（今の次元で。接続の番号も人の番号も、入れ替えの前と同じ）
pub fn resume(m: &mut Mobs, shared: &Shared, c: &Compound) -> bool {
    let f3 = crate::game::entities::nbt_f3;
    let (Some(pos), Some(vel), Some(owner), Some(owner_rid)) = (f3(c, "Pos"), f3(c, "Motion"), c.int("Owner"), c.int("OwnerRid")) else { return false };
    let rid = shared.next_entity_id();
    let mut t = Thrown::new(rid, Kind::Pearl, pos, vel, owner as ConnId, owner_rid as u64, HashSet::new(), crate::game::dim::current());
    t.age = c.int("Age").unwrap_or(0).max(0) as u32;
    t.resumed = Some(100);
    m.thrown.insert(rid, t);
    true
}

/// プレイヤーが投げる（手の物はもう減らしてある）
pub fn throw(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, id: ConnId, kind: Kind, out: &mut Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    let (speed, _, lift) = kind.physics();
    // BDS 1.26.70.3 で 4 つの向きを測った（tools/use-cmp の air.py と同じ手順）:
    // - 角度のずれ（瓶の angle_offset −20）は、見上げ・見下ろしの cos を掛けて足す（30 度下 → 12.68 度下・60 度下 → 50 度下）
    // - 人が投げるウィンドチャージは 2.25（power 1.5 の 1.5 倍）
    // - 出る所は目の高さ。雪玉・ウィンドチャージだけ 0.1 下（projectile の offset）
    let speed = if kind == Kind::WindCharge(false) { 2.25 } else { speed };
    let (yaw, pitch) = (s.yaw.to_radians(), (s.pitch + lift * s.pitch.to_radians().cos()).to_radians());
    let mut dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let drop = if matches!(kind, Kind::Snowball | Kind::IceBall | Kind::WindCharge(_)) { 0.1 } else { 0.0 };
    let eye = crate::game::survival::eye_pos(s, shared);
    let from = [eye[0], eye[1] - drop, eye[2]];
    let rid = shared.next_entity_id();
    // 人が投げるウィンドチャージだけ、向きがばらつく（BDS 1.26.70.3: 出だしの速さ 100 回で、どの軸も標準偏差 0.016〜0.020
    // ＝ 向きに 0.0075 の正規分布を足して 2.25 倍。雪玉・卵・パール・ポーションはばらつかない）
    if kind == Kind::WindCharge(false) {
        for (i, d) in dir.iter_mut().enumerate() {
            let (u, v) = (super::arrows::terrain_rand(rid, i as u32 * 2).max(1e-6), super::arrows::terrain_rand(rid, i as u32 * 2 + 1));
            *d += (-2.0 * u.ln()).sqrt() * (std::f32::consts::TAU * v).cos() * 0.0075;
        }
    }
    let viewers: HashSet<ConnId> = sessions
        .iter()
        .filter(|(_, o)| o.state == State::InGame && o.wants_chunk((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4))
        .map(|(&i, _)| i)
        .collect();
    let t = Thrown::new(rid, kind, from, dir.map(|x| x * speed), id, s.runtime_id, viewers, s.dim);
    send_to(out, &t.viewers, &add_packet(&t));
    // 音は 2 つ（どちらも投げた物の種類つき）: disappeared は物の真ん中（ウィンドチャージは 0.9 上）、
    // throw は足元 +1.32 の、向いている方へ 0.15 の所（卵だけ +1.42 で、横のずれの向きが逆）
    let egg = matches!(kind, Kind::Egg(_));
    let up = if matches!(kind, Kind::WindCharge(_)) { 0.9 } else { kind.half() };
    send_to(out, &t.viewers, &mob_sound("disappeared", [from[0], from[1] + up, from[2]], kind.entity()));
    let side = if egg { yaw.sin() } else { -yaw.sin() } * 0.15;
    let at = [s.position[0] + side, s.position[1] - 1.62 + if egg { 1.42 } else { 1.32 }, s.position[2] + yaw.cos() * 0.15];
    send_to(out, &t.viewers, &mob_sound("throw", at, kind.entity()));
    crate::script::events::other_spawned_as(rid, t.kind.entity(), t.pos, t.dim, t.kind.shot_cause());
    ents.mobs.thrown.insert(rid, t);
}

/// プレイヤーが殴った（arrows::punch から）。ウィンドチャージは跳ね返る（BDS の reflect_on_hurt。
/// 人のウィンドチャージは reflect_immunity 0.5 秒＝出て・跳ね返って 10 tick は跳ね返らない）。ほかの投げ物は何も起きない
pub fn punch(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, attacker: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(t) = ents.mobs.thrown.get_mut(&target) else { return false };
    let Kind::WindCharge(breeze) = t.kind else { return true };
    let Some(s) = sessions.get(&attacker) else { return true };
    if s.dead || s.game_mode == 6 || s.dim != t.dim || (!breeze && t.age < 10) {
        return true;
    }
    let d2: f32 = (0..3).map(|i| (s.position[i] - t.pos[i]).powi(2)).sum();
    if d2 > 8.0 * 8.0 {
        return true;
    }
    let (yaw, pitch) = (s.yaw.to_radians(), s.pitch.to_radians());
    let dir = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
    let speed = (t.vel[0] * t.vel[0] + t.vel[1] * t.vel[1] + t.vel[2] * t.vel[2]).sqrt().max(0.1);
    t.vel = dir.map(|x| x * speed);
    t.owner = attacker;
    t.owner_rid = s.runtime_id;
    t.age = 0;
    send_to(out, &t.viewers, &pk::set_actor_motion(t.rid, t.vel, 0));
    true
}

/// モブが物を投げる: ウィッチの薬・フロストバイトの氷の玉・ブリーズの風のチャージ。出る所・狙い・ばらつきは aim.rs、音は体の真ん中から
/// （BDS 1.26.70.3 12/24 bp/KaroAim1）。持ち主の人はいない（ConnId::MAX）
#[allow(clippy::too_many_arguments)]
pub fn mob_throw(m: &mut Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, mob: u64, to: [f32; 3], kind: Kind, out: &mut Outbox, rng: &mut Rng) {
    let Some(mb) = m.list.get(&mob) else { return };
    let (ball, sound) = match kind {
        Kind::Potion(..) => (aim::Ball::Potion, "throw"),
        Kind::WindCharge(_) => (aim::Ball::Wind, "shoot"),
        _ => (aim::Ball::Snow, "shoot"),
    };
    let (from, vel) = aim::aim(mb.pos, to, &aim::of(ball, mb.size().1, shared.body.difficulty()), rng);
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = mb.viewers.iter().copied().filter(|v| sessions.contains_key(v)).collect();
    let t = Thrown::new(rid, kind, from, vel, ConnId::MAX, mob, viewers, mb.dim);
    send_to(out, &t.viewers, &add_packet(&t));
    send_to(out, &t.viewers, &said(mb, sound, mb.center()));
    crate::script::events::other_spawned(rid, t.kind.entity(), t.pos, t.dim);
    m.thrown.insert(rid, t);
}

/// 投げた人のいない物（ディスペンサー）の owner
pub const NO_OWNER: ConnId = u64::MAX;

/// ディスペンサーが撃つ（雪玉・卵・ポーション・経験値の瓶・ウィンドチャージ）
pub fn dispense(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, kind: Kind, from: [f32; 3], vel: [f32; 3], out: &mut Outbox) {
    dispense_by(ents, sessions, shared, kind, from, vel, u64::MAX, out);
}

/// モブが投げる（スノーゴーレムの雪玉）。owner_rid に投げたモブ（当たったモブの仕返しの相手。zhunt::revenge）
pub fn dispense_by(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, kind: Kind, from: [f32; 3], vel: [f32; 3], owner_rid: u64, out: &mut Outbox) {
    let rid = shared.next_entity_id();
    let viewers: HashSet<ConnId> = sessions
        .iter()
        .filter(|(_, o)| o.state == State::InGame && o.wants_chunk((from[0].floor() as i32) >> 4, (from[2].floor() as i32) >> 4))
        .map(|(&i, _)| i)
        .collect();
    let t = Thrown::new(rid, kind, from, vel, NO_OWNER, owner_rid, viewers, crate::game::dim::current());
    send_to(out, &t.viewers, &add_packet(&t));
    // その場に置いただけ（spawnEntity・/summon）なら卵も Spawned
    let cause = if vel == [0.0; 3] { "Spawned" } else { t.kind.shot_cause() };
    crate::script::events::other_spawned_as(rid, t.kind.entity(), t.pos, t.dim, cause);
    ents.mobs.thrown.insert(rid, t);
}

/// 風のチャージの破裂（ブロックは壊さない）: 2×強さ の中を押す（(1−足元からの距離/(2×強さ))×knockback_scaling、向きは目の高さへ）、
/// 強さの中のドア・トラップドア・フェンスゲート・レバーを切り替える（toggles_blocks）。
/// 押す強さは BDS 1.26.66 で撮った値と合う（足元からの距離で決まる。目からの距離だと、足元で割ったとき 1.62 遠くなって弱かった。12/7 実機）。
/// 粒は LevelEvent 3614（ParticlesWindExplosion）と LevelEventGeneric 2026（originX/Y/Z・radius・size 0）、音は wind_charge.burst（BDS と同じ）。
#[allow(clippy::too_many_arguments)]
pub fn wind_burst(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, c: [f32; 3], dim: i32, power: f32, kb: f32, skip_mob: Option<u64>) {
    let breeze = power > 2.0;
    // ブリーズのチャージは 3610・data 3（BDS 1.26.70.3 12/24 bp/KaroSn1）
    out.broadcast(sessions, &if breeze { pk::level_event(3610, c, 3) } else { pk::level_event(3614, c, 1) }, None);
    out.broadcast(sessions, &burst_particles(c, power), None);
    out.broadcast(sessions, &mob_sound(if breeze { "breeze_wind_charge.burst" } else { "wind_charge.burst" }, c, ""), None);
    let r = 2.0 * power;
    // 押す強さ = knockback × (1 − 距離 ÷ (power×2)) × 見える割合。向きは、中心から「足元＋高さ×0.9」へ。今の速さに足す。
    // BDS 1.26.70.3（tools/use-cmp の wind.py。遮る物のない 20 場面が小数 4 桁で合う）:
    //  - モブの距離は「足元までの距離 − 幅の半分」（0 より小さくはしない）。投げた人自身は足元までの距離そのまま
    //  - 地面にいる相手は、重力ぶん（−0.0784）に足される（ラクダの 2.25 先の床で割ると 上 0.2426・横 0.3832）
    //  - じかに当たったモブは、傷の吹き飛び（上 0.4・横 0.4）のあとに足される（ラクダの足元近くに当てると 上 1.516・横 0.877）
    //  - 見える割合は seen()。12/10 までは、距離を足元から・向きを高さ×0.85 へ・陰を数えず、ラクダが 0.57/0.69（BDS 0.84/1.02）だった
    let push = |feet: [f32; 3], top: f32, half: f32, k_res: f32, seen: f32| -> Option<[f32; 3]> {
        let f = [feet[0] - c[0], feet[1] - c[1], feet[2] - c[2]];
        let l = ((f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt() - half).max(0.0);
        if l > r {
            return None;
        }
        let d = [f[0], f[1] + top, f[2]];
        let dl = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if dl < 1e-4 {
            return None;
        }
        let k = (1.0 - l / r) * kb * seen * (1.0 - k_res).max(0.0);
        Some([d[0] / dl * k, d[1] / dl * k, d[2] / dl * k])
    };
    {
        let Mobs { list, terrain, terrain_x, .. } = &mut *m;
        let terrain = if dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(dim).max(1) - 1] };
        for mb in list.values_mut() {
            if mb.dim != dim || mb.dead.is_some() || Some(mb.rid) == skip_mob || mb.boss || mb.def().id == super::crystal::ID {
                continue;
            }
            let d = mb.def();
            if (mb.pos[0] - c[0]).abs() > r + 2.0 || (mb.pos[1] - c[1]).abs() > r + 4.0 || (mb.pos[2] - c[2]).abs() > r + 2.0 {
                continue;
            }
            let res = super::more2::kb_resist(mb).unwrap_or(d.kb_resist);
            let (bw, bh) = mb.size();
            if push(mb.pos, bh * 0.9, bw / 2.0, res, 1.0).is_none() {
                continue;
            }
            let see = seen(terrain, shared, c, mb.pos, bw, bh);
            if let Some(v) = push(mb.pos, bh * 0.9, bw / 2.0, res, see) {
                let vy = if mb.on_ground && mb.vel[1] <= 0.0 { -0.0784 } else { mb.vel[1] };
                mb.vel = [mb.vel[0] + v[0], vy + v[1], mb.vel[2] + v[2]];
                mb.on_ground = false;
                mb.ai.stun = 10;
                // 速さの知らせは送らない（BDS は位置の知らせだけで飛ばして見せる）
            }
        }
        for (&id, s) in sessions.iter() {
            if s.state != State::InGame || s.dead || s.dim != dim || s.game_mode == 6 {
                continue;
            }
            let feet = [s.position[0], s.position[1] - 1.62, s.position[2]];
            if push(feet, 1.62, 0.0, 0.0, 1.0).is_none() {
                continue;
            }
            let see = seen(terrain, shared, c, feet, 0.6, 1.8);
            if let Some(v) = push(feet, 1.62, 0.0, 0.0, see) {
                // BDS は tick 0 で送る。地面にいる人は重力ぶんに足した値（3.45 先の床で割ると [0, 0.0477, -0.1797]）
                let g = if crate::game::anticheat::movement::on_ground(s) { -0.0784 } else { 0.0 };
                out.push(id, pk::set_actor_motion(s.runtime_id, [v[0], v[1] + g, v[2]], 0));
            }
        }
    }
    // ブロックを切り替える
    let Some(w) = shared.world() else { return };
    let rr = power.min(2.5).ceil() as i32;
    let b = [c[0].floor() as i32, c[1].floor() as i32, c[2].floor() as i32];
    use crate::game::blocks::state::{self, V};
    let mut toggled: Vec<[i32; 3]> = vec![];
    for dx in -rr..=rr {
        for dy in -rr..=rr {
            for dz in -rr..=rr {
                let p = [b[0] + dx, b[1] + dy, b[2] + dz];
                if ((dx * dx + dy * dy + dz * dz) as f32) > power * power + 1.0 || toggled.contains(&p) {
                    continue;
                }
                let Some(rid) = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block) else { continue };
                let n = state::short(&shared.blocks, rid);
                let door = (n.ends_with("_door") || n == "wooden_door") && n != "iron_door";
                let toggle = door || (n.ends_with("trapdoor") && n != "iron_trapdoor") || n.ends_with("fence_gate") || n == "lever";
                if !toggle {
                    continue;
                }
                let open = state::get_i(&shared.blocks, rid, "open_bit") != Some(1);
                let r2 = state::set(&shared.blocks, rid, &[("open_bit", V::B(open))]);
                let mut parts = vec![(p, r2)];
                if door {
                    let q = if state::get_i(&shared.blocks, rid, "upper_block_bit") == Some(1) { [p[0], p[1] - 1, p[2]] } else { [p[0], p[1] + 1, p[2]] };
                    if let Some(qr) = w.block_at(q, &shared.blocks, shared.air, shared.fallback_block) {
                        if state::short(&shared.blocks, qr) == n {
                            parts.push((q, state::set(&shared.blocks, qr, &[("open_bit", V::B(open))])));
                            toggled.push(q);
                        }
                    }
                }
                for (q, r) in parts {
                    if w.set_block(q, r, &shared.blocks, shared.air, shared.fallback_block) {
                        out.broadcast(sessions, &pk::update_block(q, r), None);
                    }
                }
                let snd = if n == "lever" { if open { "power.on" } else { "power.off" } } else if open { "door.open" } else { "door.close" };
                out.broadcast(sessions, &crate::game::blocks::sound(snd, p, rid as i32), None);
            }
        }
    }
}

/// 破裂の粒（LevelEventGeneric 2026。中身は NBT の compound の中身だけ: originX/Y/Z・radius（強さ）・size 0）
fn burst_particles(c: [f32; 3], power: f32) -> Vec<u8> {
    let mut nb = Compound::new();
    nb.insert("originX", Value::Float(c[0])).insert("originY", Value::Float(c[1])).insert("originZ", Value::Float(c[2]));
    nb.insert("radius", Value::Float(power)).insert("size", Value::Int(0));
    let body = nbt::to_bytes(Enc::Network, &nb);
    packet(pk::id5::LEVEL_EVENT_GENERIC, |w| {
        w.vari32(2026).bytes(&body[2..]);
    })
}

/// この tick の道すじ（pos から vel だけ進む）が、ブロック b の箱 bx（ブロックの中の座標）に入る点。
/// k は箱の中にいると分かった点までの割合（0〜1）。始まりがもう箱の中・入る点がその先なら None。
pub(super) fn entry(pos: [f32; 3], vel: [f32; 3], b: [i32; 3], bx: [f32; 6], k: f32) -> Option<[f32; 3]> {
    let mut k0 = 0.0f32;
    for a in 0..3 {
        let (lo, hi) = (b[a] as f32 + bx[a], b[a] as f32 + bx[a + 3]);
        if vel[a].abs() < 1e-6 {
            if pos[a] < lo || pos[a] > hi {
                return None;
            }
        } else {
            let (k1, k2) = ((lo - pos[a]) / vel[a], (hi - pos[a]) / vel[a]);
            k0 = k0.max(k1.min(k2));
        }
    }
    // 始まりがちょうど面の上（出た tick に当たる所まで動いて、次の tick に当てる矢）も当たった所はそこ
    let k0 = if k0 > -1e-3 { k0.max(0.0) } else { k0 };
    (k0 >= 0.0 && k0 <= k).then(|| [pos[0] + vel[0] * k0, pos[1] + vel[1] * k0, pos[2] + vel[2] * k0])
}

/// 閉じたゲート（投げた物の箱の上の面が 1.5。items.rs）は、マスの上の面より上から箱に入る道すじを止めない。もう箱の中から始まる道すじも同じ
/// （BDS 1.26.70.3 12/24 bp/KaroAr1: 真上から落とした矢は 45 本とも抜けて床まで落ち、真横からの矢は板に刺さる）
pub(super) fn over(bx: &[f32; 6], b: [i32; 3], pos: [f32; 3], vel: [f32; 3]) -> bool {
    bx[4] > 1.0
        && ((0..3).all(|i| pos[i] > b[i] as f32 + bx[i] && pos[i] < b[i] as f32 + bx[i + 3]) || entry(pos, vel, b, *bx, 1.0).is_none_or(|e| e[1] > b[1] as f32 + 1.0))
}

enum HitWhat {
    Player(ConnId),
    Mob(u64),
    /// 当たった面の向き（外向き）と、当たったブロックの位置
    Block([f32; 3], [i32; 3]),
}

/// 箱の面のうち、点 q がいちばん近い面の外向きの向き。
fn face_of(q: [f32; 3], b: [i32; 3], bx: [f32; 6]) -> [f32; 3] {
    let mut best = (f32::MAX, [0.0, 1.0, 0.0]);
    for a in 0..3 {
        for (side, sign) in [(a, -1.0f32), (a + 3, 1.0)] {
            let d = (q[a] - (b[a] as f32 + bx[side])).abs();
            if d < best.0 {
                let mut n = [0.0; 3];
                n[a] = sign;
                best = (d, n);
            }
        }
    }
    best.1
}

/// 破裂の中心 c から、箱（足元 feet・幅 w・高さ h）がどれだけ見えるか（0〜1）。
/// 箱の中に点を並べて（刻みは 1/(長さ×2+1)。横は余りの半分だけずらし、縦は 0.1 上げる）、中心まで見通せる点の割合。
/// BDS 1.26.70.3: 柱の上のモブの、柱の正面で割ったときの飛び方 12 場面がこの数え方で合う
/// （ブタ 24/27・15/27・3/27、ニワトリ 12/27・6/27、ウシ 30/36・12/36・6/36、ラクダ 125/150・77/150）。縦を上げないと下の段が全部陰になって合わない。
pub(super) fn seen(t: &mut super::physics::Terrain, sh: &Shared, c: [f32; 3], feet: [f32; 3], w: f32, h: f32) -> f32 {
    // 中心と体を囲む箱に、当たりのあるブロックが 1 つも無ければ全部見える（開けた所の TNT・爆発で点を数えない）
    let lo = [0, 1, 2].map(|i| (c[i].min(if i == 1 { feet[1] } else { feet[i] - w / 2.0 })).floor() as i32);
    let hi = [0, 1, 2].map(|i| (c[i].max(if i == 1 { feet[1] + h + 0.1 } else { feet[i] + w / 2.0 })).floor() as i32);
    if (lo[0]..=hi[0]).all(|x| (lo[2]..=hi[2]).all(|z| (lo[1]..=hi[1]).all(|y| t.boxes(sh, [x, y, z]).is_empty()))) && !super::physics::border_in(sh, [lo[0], lo[2]], [hi[0], hi[2]]) {
        return 1.0;
    }
    let (sx, sy) = (1.0 / (w * 2.0 + 1.0), 1.0 / (h * 2.0 + 1.0));
    let off = (1.0 - (1.0 / sx).floor() * sx) / 2.0;
    let (mut hit, mut all) = (0, 0);
    let mut fx = 0.0f32;
    while fx <= 1.0 {
        let mut fy = 0.0f32;
        while fy <= 1.0 {
            let mut fz = 0.0f32;
            while fz <= 1.0 {
                let p = [feet[0] - w / 2.0 + w * fx + off, feet[1] + h * fy + 0.1, feet[2] - w / 2.0 + w * fz + off];
                // ボーダーの柱の向こうは、上が開いていても陰（BDS 1.26.70.3 12/25 bp/KaroBordM: 3.5 先の牛の傷が 3.7 → 1）
                if super::physics::sees(t, sh, p, c) {
                    hit += 1;
                }
                all += 1;
                fz += sx;
            }
            fy += sy;
        }
        fx += sx;
    }
    if all == 0 { 1.0 } else { hit as f32 / all as f32 }
}

/// 次の tick に送る RemoveActor（出た tick に当たった投げ物。見る人, 番号）
static LATER: std::sync::Mutex<Vec<(HashSet<ConnId>, u64)>> = std::sync::Mutex::new(Vec::new());

pub(super) fn tick(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    for (v, rid) in std::mem::take(&mut *LATER.lock().unwrap()) {
        send_to(out, &v, &pk::remove_actor(rid as i64));
    }
    if m.thrown.is_empty() {
        return;
    }
    let mut landed: Vec<(u64, [f32; 3], HitWhat)> = vec![];
    let mut gone = vec![];
    {
        let Mobs { thrown, terrain, terrain_x, list, .. } = &mut *m;
        for t in thrown.values_mut() {
            let _dim = crate::game::dim::enter(t.dim);
            let terrain = if t.dim == 0 { &mut *terrain } else { &mut terrain_x[crate::game::dim::idx(t.dim).max(1) - 1] };
            if let Some(wait) = t.resumed {
                // 投げた人が戻る前に着くと、その人を運べない
                if wait > 0 && !sessions.get(&t.owner).is_some_and(|s| s.state == State::InGame) {
                    t.resumed = Some(wait - 1);
                    continue;
                }
                for i in newcomers(sessions, &mut t.viewers, t.dim, t.pos) {
                    out.push(i, add_packet(t));
                    out.push(i, t.flags_packet(t.kind.flags() | (1 << 14) | (1 << 34)));
                }
            }
            t.age += 1;
            if t.age > 1200 || crate::world::terrain_gen::in_void(t.pos[1]) {
                gone.push(t.rid);
                continue;
            }
            let speed = (t.vel[0] * t.vel[0] + t.vel[1] * t.vel[1] + t.vel[2] * t.vel[2]).sqrt();
            let steps = (speed / 0.1).ceil().max(1.0) as i32;
            let mut hit = None;
            'walk: for i in 1..=steps {
                let k = i as f32 / steps as f32;
                let p = [t.pos[0] + t.vel[0] * k, t.pos[1] + t.vel[1] * k, t.pos[2] + t.vel[2] * k];
                for (&id, s) in sessions.iter() {
                    if s.state != State::InGame || s.dead || s.game_mode == 6 || (id == t.owner && t.age < 5) || s.dim != t.dim {
                        continue;
                    }
                    // 人が投げた物は、当たってよくない人をすり抜ける（12/20 #1547。arrows.rs と同じ）
                    if t.owner != ConnId::MAX && id != t.owner {
                        let ok = match sessions.get(&t.owner) {
                            Some(o) => crate::game::combat::pvp_allowed_by(shared, o, s, "projectile"),
                            None => crate::game::combat::pvp_allowed_unknown(shared),
                        };
                        if !ok {
                            continue;
                        }
                    }
                    let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                    if (p[0] - f[0]).abs() < 0.4 && (p[2] - f[2]).abs() < 0.4 && p[1] > f[1] - 0.1 && p[1] < f[1] + 1.9 {
                        hit = Some((p, HitWhat::Player(id)));
                        break 'walk;
                    }
                }
                // モブの箱。ポーション・経験値の瓶は 0.3 手前で割れる（BDS 1.26.70.3: 正面が 5.65 のラクダに 5.35、6.2 のハスクに 5.9。
                // 雪玉・卵・矢は箱ちょうど）。当たった所は、この tick の道すじが箱に入る点
                let grow: f32 = if matches!(t.kind, Kind::Potion(..) | Kind::XpBottle) { 0.3 } else { 0.0 };
                let near = |mb: &Mob, m: f32| -> [f32; 6] {
                    let (w, h) = mb.size();
                    [mb.pos[0] - w / 2.0 - m, mb.pos[1] - m, mb.pos[2] - w / 2.0 - m, mb.pos[0] + w / 2.0 + m, mb.pos[1] + h + m, mb.pos[2] + w / 2.0 + m]
                };
                if let Some((&r, mb)) = list.iter().find(|(_, mb)| {
                    let bx = near(mb, grow.max(0.05));
                    mb.dead.is_none() && (mb.rid != t.owner_rid || t.age >= 5) && p[0] > bx[0] && p[0] < bx[3] && p[1] > bx[1] && p[1] < bx[4] && p[2] > bx[2] && p[2] < bx[5]
                }) {
                    // 余白（0.05）に触れただけで、道すじが箱に入らないものは当たりにしない
                    // （柱の上のブタの足元すれすれ＝柱の正面に当たるウィンドチャージが、ブタに当たったことになっていた）
                    let bx = near(mb, grow);
                    let inside = p[0] > bx[0] && p[0] < bx[3] && p[1] > bx[1] && p[1] < bx[4] && p[2] > bx[2] && p[2] < bx[5];
                    if let Some(q) = entry(t.pos, t.vel, [0, 0, 0], bx, 1.0).or(inside.then_some(p)) {
                        hit = Some((q, HitWhat::Mob(r)));
                        break 'walk;
                    }
                }
                let b = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
                for bx in terrain.clip(shared, b).iter() {
                    let l = [p[0] - b[0] as f32, p[1] - b[1] as f32, p[2] - b[2] as f32];
                    if l[0] >= bx[0] && l[0] <= bx[3] && l[1] >= bx[1] && l[1] <= bx[4] && l[2] >= bx[2] && l[2] <= bx[5] {
                        if over(bx, b, t.pos, t.vel) {
                            continue;
                        }
                        // 当たった所 = この tick の道すじが箱に入る点（BDS 1.26.70.3: 床なら y は床の高さちょうど）。
                        // 道すじの始まりがもう箱の中なら、少し手前に戻す（前のやり方）
                        let back = 0.3 / speed.max(0.01);
                        let q = entry(t.pos, t.vel, b, *bx, k).unwrap_or([p[0] - t.vel[0] * back, p[1] - t.vel[1] * back, p[2] - t.vel[2] * back]);
                        // 鐘に当たると鳴る
                        let rid = terrain.block(shared, b);
                        super::bell::projectile_hit(sessions, shared, out, t.dim, b, rid, t.vel);
                        // 的ブロック: 8 tick の信号
                        if crate::game::blocks::state::short(&shared.blocks, rid) == "target" {
                            crate::game::redstone::target_hit(t.dim, b, q, false);
                        }
                        crate::game::ticking::shot::hit(shared, t.dim, b, rid, false);
                        // 大きなドリップリーフの葉は、飛び道具が当たるとすぐ傾く（ticking/dripleaf.rs）
                        if crate::game::blocks::state::short(&shared.blocks, rid) == "big_dripleaf" {
                            crate::game::ticking::dripleaf::projectile_hit(t.dim, b);
                        }
                        hit = Some((q, HitWhat::Block(face_of(q, b, *bx), b)));
                        break 'walk;
                    }
                }
            }
            if let Some((p, what)) = hit {
                // ウィンドチャージが人に当たったときは、その tick の移動の終わりで割れる（BDS 1.26.66 で撮った位置。ブロックは当たった所）。
                // モブは当たった所（BDS 1.26.70.3: 正面が 5.65 のラクダに 5.65・10.65 のラクダに 10.65）
                let p = if matches!(t.kind, Kind::WindCharge(_)) && matches!(what, HitWhat::Player(_)) { [t.pos[0] + t.vel[0], t.pos[1] + t.vel[1], t.pos[2] + t.vel[2]] } else { p };
                landed.push((t.rid, p, what));
                continue;
            }
            let g = t.kind.physics().1;
            t.pos = [t.pos[0] + t.vel[0], t.pos[1] + t.vel[1], t.pos[2] + t.vel[2]];
            // inertia（パール・ウィンドチャージは 1.0 = 遅くならない）
            let drag = t.kind.inertia();
            t.vel = [t.vel[0] * drag, t.vel[1] * drag - g, t.vel[2] * drag];
            // 2 tick 目から見せる（14 名札・34 動いている。BDS と同じ）。そのあとは毎 tick 位置と向き
            if t.age == 1 {
                send_to(out, &t.viewers, &t.flags_packet(t.kind.flags() | (1 << 14) | (1 << 34)));
            }
            // 2 tick めに reappeared（物の真ん中。BDS 1.26.70.3。2 tick めに当たったときは land() が当たった所で鳴らす）
            if t.age == 2 && t.owner != NO_OWNER {
                send_to(out, &t.viewers, &mob_sound("reappeared", [t.pos[0], t.pos[1] + t.kind.half(), t.pos[2]], t.kind.entity()));
            }
            if let Some(p) = t.delta() {
                send_to(out, &t.viewers, &p);
            }
        }
    }
    for (rid, p, what) in landed {
        // 当たりの傷が終わるまで一覧に残す（矢と同じ。前は先に取り除いていて、アドオンの entityHurt から風玉が「もう無い」に見え、
        // damagingProjectile の getComponent が InvalidEntityError になっていた。12/26 資源2 のブリーズ）
        let Some(t) = m.thrown.get(&rid).cloned() else { continue };
        let _dim = crate::game::dim::enter(t.dim);
        // karo の projectileHit（before。取消すると何も起きずに消える）と、正式の projectileHitEntity・projectileHitBlock（after）
        let lent = crate::script::active();
        if lent {
            std::mem::swap(m, &mut ents.mobs);
        }
        let cancel = script_hit(if lent { &ents.mobs } else { &*m }, shared, sessions, &t, p, &what);
        if lent {
            std::mem::swap(m, &mut ents.mobs);
        }
        if cancel || !matches!(t.kind, Kind::WindCharge(_)) {
            m.thrown.remove(&rid);
        }
        if t.age == 1 {
            // 出た tick に当たった: 当たった粒・音はいま、RemoveActor は次の tick（BDS 1.26.70.3: 1 ブロック先の村人に雪玉 → 粒は出た tick、
            // SetActorData と RemoveActor は次の tick）。同じ tick に AddActor と RemoveActor を送ると、クライアントに投げた物が空中に残った（12/12 資源4）
            LATER.lock().unwrap().push((t.viewers.clone(), rid));
        } else {
            send_to(out, &t.viewers, &pk::remove_actor(rid as i64));
        }
        if !cancel {
            land(m, ents, shared, sessions, out, rng, &t, p, what);
            crate::script::events::clear_damager(); // 傷にならなかった当たりの分を残さない（arrows.rs と同じ）
        }
        m.thrown.remove(&rid);
        crate::script::events::proj_gone(rid, t.kind.entity());
    }
    for rid in gone {
        if let Some(t) = m.thrown.remove(&rid) {
            send_to(out, &t.viewers, &pk::remove_actor(rid as i64));
            crate::script::events::proj_gone(rid, t.kind.entity());
        }
    }
}

/// 投げ物が当たる所のスクリプト: karo の projectileHit（before。取消なら true）と、正式の projectileHitEntity・projectileHitBlock（after）。
/// 購読が無ければ何も作らない
fn script_hit(m: &Mobs, shared: &Shared, sessions: &HashMap<ConnId, Session>, t: &Thrown, p: [f32; 3], what: &HitWhat) -> bool {
    use crate::script::events::{self as se, k};
    let karo = crate::script::kevents_dmg::wants_projectile();
    let official = se::wants_any(&[k::PROJ_ENT, k::PROJ_BLOCK]);
    if !karo && !official {
        return false;
    }
    let proj = serde_json::json!({ "id": t.rid.to_string(), "p": 0, "t": t.kind.entity(), "l": p, "d": t.dim });
    let src = match sessions.get(&t.owner) {
        Some(s) => se::pdesc(s),
        None => m.list.get(&t.owner_rid).map(se::mdesc).unwrap_or(serde_json::Value::Null),
    };
    let ent = match what {
        HitWhat::Player(id) => sessions.get(id).map(se::pdesc),
        HitWhat::Mob(r) => m.list.get(r).map(se::mdesc),
        HitWhat::Block(..) => None,
    };
    let blk = match what {
        HitWhat::Block(_, b) => Some((se::bdesc_at(shared, *b), super::arrows::hit_face(t.vel))),
        _ => None,
    };
    if karo && crate::script::kevents_dmg::projectile_before(proj.clone(), src.clone(), t.dim, p, t.vel, ent.clone(), blk.clone()) {
        return true;
    }
    if official {
        se::projectile_hit(proj, src, t.dim, p, t.vel, ent, blk);
    }
    false
}

/// LevelEvent 2009 の data: iconcrack（14）＋ 物の番号 << 16
fn icon_crack(shared: &Shared, item: &str) -> i32 {
    let id = shared.tables.by_name(item).map(|i| i.id as i32).unwrap_or(0);
    (id << 16) | 14
}

#[allow(clippy::too_many_arguments)]
fn land(m: &mut Mobs, ents: &mut Entities, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng, t: &Thrown, p: [f32; 3], what: HitWhat) {
    use crate::game::survival;
    let owner_name = sessions.get(&t.owner).map(|s| s.identity.display_name.clone());
    // 当たった相手への小さなノックバック（雪玉・卵・パール）。横も上も 0.4（BDS 1.26.70.3・12/25 par/bp/KaroRod1: 前は上が 0.3 だった）
    let knock = |sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, id: ConnId| {
        if let Some(s) = sessions.get_mut(&id) {
            let src = survival::Source { key: "death.attack.thrown", armour: true, resistance: true, fire: false, attacker: owner_name.clone() };
            // アドオンが断った傷（beforeEvents.entityHurt）・傷を受けない人は、吹き飛びもしない（12/25 #1639 保護された場所で飛ばされていた）
            if survival::hurt(s, shared, 0.0001, src) <= 0.0 {
                return;
            }
            let l = (t.vel[0] * t.vel[0] + t.vel[2] * t.vel[2]).sqrt().max(1e-3);
            let pkt = pk::set_actor_motion(s.runtime_id, [t.vel[0] / l * 0.4, 0.4, t.vel[2] / l * 0.4], 0);
            out.broadcast(sessions, &pkt, None);
        }
    };
    // 当たった振動（スカルクセンサー・ウォーデン）
    super::sculk::vibrate(t.dim, p, (t.owner != ConnId::MAX).then_some(t.owner), super::sculk::VKind::Projectile);
    // 当たった音（BDS 1.26.70.3: 瓶は land・ほかは undefined。どちらも投げた物の種類つき）。2 tick めなら reappeared も
    // （氷の玉は当たった音が無い）
    // ディスペンサーが出した物（持ち主なし・owner_rid も無し）も鳴る（BDS: 瓶の land。12/10 までは人が投げた物だけだった）
    if (t.owner != NO_OWNER || t.owner_rid == u64::MAX) && t.kind != Kind::IceBall {
        let snd = if matches!(t.kind, Kind::XpBottle | Kind::Potion(..)) { "land" } else { "undefined" };
        send_to(out, &t.viewers, &mob_sound(snd, p, t.kind.entity()));
        if t.age == 2 {
            send_to(out, &t.viewers, &mob_sound("reappeared", [p[0], p[1] + t.kind.half(), p[2]], t.kind.entity()));
        }
    }
    match t.kind {
        Kind::WindCharge(breeze) => {
            // 当たった相手に 1（ノックバックつき）、そのあと破裂（power 1.2・knockback 1.22 / ブリーズ 3.0・0.6）
            let by = (t.owner != ConnId::MAX).then_some((t.owner, 0));
            // 傷の間はモブと風玉を ents へ戻す（arrows.rs の lent と同じ。アドオンの entityHurt から読めるように）
            let lent = crate::script::active();
            if lent {
                std::mem::swap(m, &mut ents.mobs);
            }
            let mut back = None;
            {
            // SAFETY: lent のとき本物は ents.mobs にある。この中で ents には触れない
            let m: &mut Mobs = if lent { unsafe { &mut *(&mut ents.mobs as *mut Mobs) } } else { &mut *m };
            match what {
                // ディスペンサーの（持ち主のいない）ウィンドチャージは人を傷つけない（BDS 1.26.66 で確かめた。押すのは破裂で）
                HitWhat::Player(_) if t.owner_rid == u64::MAX => {}
                HitWhat::Player(id) => {
                    use crate::script::events as se;
                    let who = m.list.get(&t.owner_rid).map(se::mdesc).or_else(|| sessions.get(&t.owner).map(se::pdesc)).unwrap_or(serde_json::Value::Null);
                    se::damager(who, Some(serde_json::json!({ "id": t.rid.to_string(), "p": 0, "t": t.kind.entity(), "l": p, "d": t.dim })));
                    // ブリーズの玉は難しさで変わる（BDS 1.26.70.3: ノーマル 1・ハード 1.5）
                    let dmg = if breeze { difficulty_scale(1.0, shared.body.difficulty()) } else { 1.0 };
                    if let Some(s) = sessions.get_mut(&id) {
                        let src = survival::Source { key: "death.attack.windCharge", armour: true, resistance: true, fire: false, attacker: owner_name.clone().or(Some("%entity.breeze.name".into())) };
                        survival::hurt(s, shared, dmg, src);
                    }
                }
                HitWhat::Mob(r) => {
                    if let (true, Some(o)) = (by.is_none(), m.list.get(&t.owner_rid)) {
                        crate::script::events::damager(crate::script::events::mdesc(o), None);
                    }
                    if let Some(mb) = m.list.get_mut(&r) {
                        // 吹き飛ぶ向きは、飛んできた向き（雪玉・矢と同じ。前は「物のいた所→モブの真ん中」で、小さいモブは横へそれていた）
                        mb.hurt(1.0, &Hit { player: by, fire: false, from: Some([mb.pos[0] - t.vel[0], mb.pos[1], mb.pos[2] - t.vel[2]]), kb: 0.0, cause: "wind_charge" }, out);
                    }
                    if by.is_none() {
                        back = Some(r);
                    }
                }
                HitWhat::Block(..) => {}
            }
            }
            if lent {
                std::mem::swap(m, &mut ents.mobs);
            }
            m.thrown.remove(&t.rid);
            if let Some(r) = back {
                super::mobfight::revenge(m, t.owner_rid, r, out, rng);
            }
            let (power, kb) = if breeze { (3.0, 0.6) } else { (1.2, 1.22) };
            // ブロックに当たったときは、当たった面から 0.25 離れた所で破裂
            // （BDS 1.26.70.3: 床なら 0.25 上・z 6.0 の壁の正面なら 5.75。12/10 までは壁でも 0.25 上にしていた。天井は測っていない）
            let c = if let HitWhat::Block(n, _) = what { [p[0] + n[0] * 0.25, p[1] + n[1] * 0.25, p[2] + n[2] * 0.25] } else { p };
            wind_burst(m, shared, sessions, out, c, t.dim, power, kb, breeze.then_some(t.owner_rid));
        }
        Kind::Snowball | Kind::IceBall | Kind::Egg(_) => {
            // 当たった粒（particle_on_hit 6 個。雪玉は snowballpoof = 15、卵は iconcrack = 14 ＋ 卵の絵、フロストバイトの氷は iceballbreak = 105。
            // BDS 1.26.70.3 12/24 bp/KaroAim1: 氷は 402 回とも 105・雪玉は 18 回とも 15。前は氷も雪玉の白い粒だった）
            let data = match t.kind {
                Kind::Egg(v) => icon_crack(shared, ["minecraft:egg", "minecraft:brown_egg", "minecraft:blue_egg"][v.min(2) as usize]),
                Kind::IceBall => 105,
                _ => 15,
            };
            for _ in 0..6 {
                out.broadcast(sessions, &pk::level_event(2009, p, data), None);
            }
            match what {
                // ディスペンサーの（持ち主のいない）雪玉・卵は、人に当たっても何も起きない（BDS 1.26.66 で確かめた）
                HitWhat::Player(_) if t.owner_rid == u64::MAX => {}
                HitWhat::Player(id) => knock(sessions, out, id),
                HitWhat::Mob(r) => {
                    let mut hit_back = false;
                    if let Some(mb) = m.list.get_mut(&r) {
                        // 雪玉はブレイズに 3
                        let dmg = if t.kind == Kind::Snowball && mb.def().id == "minecraft:blaze" { 3.0 } else { 0.0 };
                        // 吹き飛ぶ向きは飛んできた向き
                        let h = Hit { player: (t.owner != NO_OWNER).then_some((t.owner, 0)), fire: false, from: Some([mb.pos[0] - t.vel[0], mb.pos[1], mb.pos[2] - t.vel[2]]), kb: 0.0, cause: "projectile" };
                        // 傷が無くても、当たると赤くなって吹き飛ぶ（BDS 1.26.70.3: 雪玉・卵でラクダが 0.4/0.4 で飛ぶ。12/10 までは何も起きなかった）
                        let touched = if dmg > 0.0 { mb.hurt(dmg, &h, out) > 0.0 } else { mb.flinch(&h, out) };
                        if touched && t.owner != NO_OWNER {
                            mb.anger(Some(t.owner), rng, out);
                        } else if touched && t.owner_rid != u64::MAX {
                            // モブが投げた雪玉（スノーゴーレム）: 投げたモブに仕返しする（ゾンビピグリンは zhunt::revenge）
                            hit_back = true;
                        }
                    }
                    if hit_back {
                        super::mobfight::revenge(m, t.owner_rid, r, out, rng);
                    }
                }
                HitWhat::Block(..) => {}
            }
            if matches!(t.kind, Kind::Egg(_)) && rng.range(0, 7) == 0 {
                if let Some(def) = tables().find("minecraft:chicken") {
                    let n = if rng.range(0, 31) == 0 { 4 } else { 1 };
                    for _ in 0..n {
                        // 出るのは子（egg.json の spawn_chance の spawn_baby。minecraft.wiki「Egg」: 1/8 でヒヨコ）。
                        // 12/25 までは entity_spawned で出していて、20 回に 19 回は大人のニワトリだった
                        // 人が離れても消えない（BDS 1.26.70.3 12/24: 投げた卵のヒヨコ 4 体は、55 マス離れて 1200 tick たっても全部残った）
                        let r = m.spawn_ex(shared, def, [p[0], p[1].floor() + 0.0, p[2]], rng.f32() * 360.0, true, Some("minecraft:entity_born"));
                        // 茶色の卵は暑い所・青い卵は寒い所の姿（番号は climate_variant と同じ並び）
                        if let (Kind::Egg(v), Some(c)) = (&t.kind, m.list.get_mut(&r)) {
                            c.ai.x.prop = (*v).min(2) as i32;
                        }
                    }
                }
            }
        }
        Kind::Pearl => {
            if let HitWhat::Player(id) = what {
                knock(sessions, out, id);
            }
            // モブに当たると、雪玉と同じく赤くなって吹き飛ぶ（BDS 1.26.70.3）
            if let HitWhat::Mob(r) = what {
                if let Some(mb) = m.list.get_mut(&r) {
                    let h = Hit { player: (t.owner != NO_OWNER).then_some((t.owner, 0)), fire: false, from: Some([mb.pos[0] - t.vel[0], mb.pos[1], mb.pos[2] - t.vel[2]]), kb: 0.0, cause: "projectile" };
                    if mb.flinch(&h, out) && t.owner != NO_OWNER {
                        mb.anger(Some(t.owner), rng, out);
                    }
                }
            }
            if let Some(s) = sessions.get_mut(&t.owner).filter(|s| s.runtime_id == t.owner_rid) {
                // karo の playerWarp（before で取消・行き先の書き換え、after。script/kevents_dmg.rs）
                // 行き先は、ブロックに当たる前の tick にパールがいた所（BDS 1.26.70.3。壁や床にめり込まない）。
                // 粒 2013 は当たった所・音の出来事 1032 は元いた所と行き先の目の高さ
                // モブに当たったときも同じ（1 tick 1.5 ブロックなので、5.65 で当たると行き先は 4.5）
                let mut to = if t.age > 1 { t.pos } else { p };
                if !s.dead && !crate::script::kevents_dmg::warp_before(s, &mut to, "EnderPearl") {
                    let old = s.position;
                    let from = [old[0], old[1] - 1.62, old[2]];
                    s.teleport([to[0], to[1] + 1.62, to[2]]);
                    crate::script::kevents_dmg::warped(s, from, to, "EnderPearl");
                    if matches!(s.game_mode, 0 | 2) {
                        survival::hurt(s, shared, 5.0, survival::Source { key: "death.attack.fall", armour: false, resistance: true, fire: false, attacker: None });
                    }
                    let pos = s.position;
                    out.broadcast(sessions, &pk::level_event(2013, p, 0), None);
                    out.broadcast(sessions, &pk::level_event(1032, old, 0), None);
                    out.broadcast(sessions, &pk::level_event(1032, pos, 0), None);
                }
            }
            // 5% でエンダーマイト
            if rng.range(0, 19) == 0 {
                if let Some(def) = tables().find("minecraft:endermite") {
                    m.spawn(shared, def, p, 0.0, false);
                }
            }
        }
        Kind::XpBottle => {
            let amount = 3 + rng.range(0, 4) + rng.range(0, 4);
            ents.orbs.spawn(shared, sessions, out, p, amount, rng);
            // 割れる音は出来事 2002 がクライアントで鳴らす（BDS は glass の音を別に送らない）
            out.broadcast(sessions, &crate::proto::packets::level_event(2002, p, 0xff38_5dc6u32 as i32), None);
        }
        Kind::Potion(meta, lingering) => {
            out.broadcast(sessions, &crate::proto::packets::level_event(2002, p, effects::potion_colour(meta)), None);
            // スプラッシュは瓶のかけら（iconcrack ×5）も（BDS と同じ。残留は出さない）
            if !lingering {
                let data = icon_crack(shared, "minecraft:splash_potion");
                for _ in 0..5 {
                    out.broadcast(sessions, &pk::level_event(2009, p, data), None);
                }
            }
            // 残留ポーション: 当たったブロックの真ん中に雲を出す（BDS 1.26.70.3。雲が効かせる。cloud.rs）
            if lingering {
                let c = [p[0].floor() + 0.5, p[1].floor() + 0.5, p[2].floor() + 0.5];
                super::cloud::spawn(m, shared, sessions, out, c, meta);
                return;
            }
            let fx = effects::potion_effects(meta);
            let scale_t = 1.0;
            // 効き目は、割れた点から相手の箱（0.3 ふくらませる）までの距離で決まる: 1 − 距離 ÷ 4（BDS 1.26.70.3 で投げた人の受けた量から。
            // 真ん中どうしが 3.85 先で毒 45 秒が 169 tick・3.26 先で負傷 I が 2・2.85 先で治癒 I が 2・4.4 先は 0。0.3 手前で割れるので、
            // じかに当たった相手は距離 0 = 満額。真ん中どうしの距離ではない）。
            // 即時の回復・ダメージもこの割合（四捨五入）。12/10 までは即時はいつも満額で、離れて投げた人も 6 を受けていた
            let gap = |lo: [f32; 3], hi: [f32; 3]| -> f32 {
                let mut d2 = 0.0f32;
                for a in 0..3 {
                    let g = (lo[a] - 0.3 - p[a]).max(p[a] - hi[a] - 0.3).max(0.0);
                    d2 += g * g;
                }
                d2.sqrt()
            };
            // 即時ダメージは投げた者からの傷（当たると投げた者の向きから吹き飛ぶ。BDS: ラクダが 0.4/0.4）
            let thrower = sessions.get(&t.owner).map(|s| [s.position[0], s.position[1] - 1.62, s.position[2]]);
            let src = Hit { player: (t.owner != NO_OWNER && t.owner != ConnId::MAX).then_some((t.owner, 0)), fire: false, from: thrower, kb: 0.0, cause: "magic" };
            for (_, s) in sessions.iter_mut() {
                if s.state != State::InGame || s.dead || s.dim != t.dim {
                    continue;
                }
                let f = [s.position[0], s.position[1] - 1.62, s.position[2]];
                let k = 1.0 - gap([f[0] - 0.3, f[1], f[2] - 0.3], [f[0] + 0.3, f[1] + 1.8, f[2] + 0.3]) / 4.0;
                if k <= 0.0 {
                    continue;
                }
                if meta == 0 {
                    s.body.fire_ticks = 0;
                }
                for &(eid, amp, ticks) in &fx {
                    if effects::is_instant(eid) {
                        survival::instant_scaled(s, shared, eid, amp, k);
                    } else {
                        let tk = (ticks as f32 * k * scale_t).round() as i32;
                        if tk > 20 {
                            s.add_effect(eid, amp, tk, true);
                        }
                    }
                }
            }
            // モブ（ウィッチ）の薬で傷ついたモブと、悪い効果をかけられたウィッチ
            let (by_mob, mut stung) = (t.owner == ConnId::MAX && t.owner_rid != u64::MAX, Vec::new());
            for (_, mb) in m.list.iter_mut() {
                if mb.dead.is_some() || mb.dim != t.dim || super::lifeless(mb) {
                    continue;
                }
                let (bw, bh) = mb.size();
                let k = 1.0 - gap([mb.pos[0] - bw / 2.0, mb.pos[1], mb.pos[2] - bw / 2.0], [mb.pos[0] + bw / 2.0, mb.pos[1] + bh, mb.pos[2] + bw / 2.0]) / 4.0;
                if k <= 0.0 {
                    continue;
                }
                if meta == 0 {
                    mb.fire_ticks = 0;
                    mb.meta_dirty = true;
                    super::axolotl::splashed(mb);
                }
                for &(eid, amp, ticks) in &fx {
                    if effects::is_instant(eid) {
                        if mb.instant(eid, amp, k, false, Some(&src), out) > 0.0 && by_mob {
                            stung.push(mb.rid);
                        }
                    } else {
                        let tk = (ticks as f32 * k * scale_t).round() as i32;
                        if tk >= 1 {
                            mb.add_effect(eid, amp, tk, true, out);
                            if by_mob && mb.def().id == super::witch::ID && matches!(eid, effects::POISON | effects::WEAKNESS | effects::SLOWNESS) {
                                stung.push(mb.rid);
                            }
                        }
                    }
                }
            }
            // 投げたウィッチに仕返しする（minecraft.wiki「Witch」の統合版: 傷つけたモブなら、ほかのウィッチや邪悪な村人にも薬を投げる）
            for r in stung {
                super::mobfight::revenge(m, t.owner_rid, r, out, rng);
            }
        }
    }
}

impl Thrown {
    /// スクリプト・コマンドから消す（次の tick で消える）
    pub fn discard(&mut self) {
        self.age = u32::MAX / 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 引き継ぎのファイルを通しても、投げた人・位置・速さ・飛んだ時間は同じまま続く。投げた人が戻るまでは止まって待つ
    #[test]
    fn pearl_goes_on_after_handoff() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        let file = std::env::temp_dir().join(format!("karo-pearl-{}.nbt", std::process::id()));
        let step = |e: &mut Entities| {
            let mut m = std::mem::take(&mut e.mobs);
            tick(&mut m, e, &sh, &mut HashMap::new(), &mut Outbox::new(), &mut Rng::new());
            e.mobs = m;
        };
        let state = |e: &Entities| e.mobs.thrown.values().map(|t| (t.kind, t.pos, t.vel, t.owner, t.owner_rid, t.age)).collect::<Vec<_>>();
        let mut a = Entities::default();
        a.mobs.thrown.insert(1, Thrown::new(1, Kind::Pearl, [4.5, -40.0, 8.5], [0.1, 1.2, 0.3], 7, 42, HashSet::new(), 0));
        (0..9).for_each(|_| step(&mut a));
        // 渡すのは、人が投げたパールだけ
        a.mobs.thrown.insert(2, Thrown::new(2, Kind::Snowball, [4.5, -40.0, 8.5], [0.0; 3], 7, 42, HashSet::new(), 0));
        a.mobs.thrown.insert(3, Thrown::new(3, Kind::Pearl, [4.5, -40.0, 8.5], [0.0; 3], NO_OWNER, u64::MAX, HashSet::new(), 0));
        assert_eq!(a.handoff_save(&file, &sh, true, &[]).unwrap(), 1);
        a.mobs.thrown.retain(|&r, _| r == 1);
        let mut b = Entities::default();
        assert_eq!(b.handoff_load(&file, &sh, &mut vec![]), 1);
        assert_eq!(state(&b), state(&a));
        (0..100).for_each(|_| step(&mut b));
        assert_eq!(state(&b), state(&a));
        (0..5).for_each(|_| step(&mut a));
        (0..5).for_each(|_| step(&mut b));
        assert_eq!(state(&b), state(&a));
    }
}
