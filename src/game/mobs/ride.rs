//! 乗る: 馬・ロバ・ラバ・ブタ・ストライダー（鞍）とボート・トロッコ。
//!
//! - 乗る: SetActorLink（type 1 = 操る人）を見ている人全員へ。乗った人の状態に「乗っている」（フラグ 2）と席の位置（56）。
//!   席は BDS の minecraft:rideable の seats.position に、プレイヤーの目の高さの分（1.22。Nukkit のブタ 1.85 = 0.63 + 1.22 と同じ）を足す。
//! - 動かし方は 2 通り:
//!   1. クライアントが動かす（実機。乗り物の MoveActorAbsolute を送ってくるか、自分の位置を動かしてくる）→ その位置に合わせ、ほかの人へ配る。
//!   2. クライアントが動かさない（gophertunnel など）→ PlayerAuthInput の MoveVector と向きでサーバーが動かす。
//! - 降りる: しゃがむ（StartSneaking）か Interact の 3。乗り物の横へ戻す。
//! - 野生の馬は乗ると暴れる: 2〜5 秒ごとに「気性」の確率で懐く（BDS の tamemount: 気性 0〜100、失敗のたびに +5）。
//! - ボート: 水の上で前へ 0.3/tick まで、左右で向きを変える。トロッコはレールに沿って動く（cart.rs）。乗った人が前を押すと、止まりかけのときだけ見ている向きへ押す。
//!
//! - 馬の跳ぶ: 実機は乗り物をクライアントが動かす（跳ぶのもクライアント。AddActor に minecraft:horse.jump_strength を付ける）。
//!   サーバーが動かすとき（gophertunnel など）は、跳ぶキーを押している tick を数え、離したら Java と同じ式で跳ぶ
//!   （力 = 10 tick まで 0.1×tick、それより長いと 0.8 + 0.2/(tick-9)。上へ 跳ぶ力×力、前へ 0.4×力）。
//!   跳ぶ力は馬 0.4〜1.0・ロバ/ラバ 0.5（BDS の minecraft:horse.jump_strength）。
//! - ボートの 2 人目: 2 人目は後ろの席（BDS: 1 人なら [0,-0.2,0]、2 人なら前 [0.2,-0.2,0]・後ろ [-0.6,-0.2,0]、SetActorLink 2 = 乗客）。
//!   操る人が降りたら乗客が操る人になる。チェスト付きボートは 1 人（[0.2,-0.2,0]）。
//! - 持ち物: しゃがんで触るか、乗って持ち物を開く。チェスト付きボート 27・馬/オウムガイ 2（鞍・鎧）・ラクダ 1（鞍）・チェストを付けたロバ/ラバ 16（0 番は鞍）・
//!   ラマ 1 + 強さ×3（0 番はじゅうたん）。馬の画面（種類 12）は UpdateEquip で開く（update_equip）。
//!   中身は ItemStackRequest の LEVEL_ENTITY（7）・HorseEquip（27）。馬の鞍の場所に鞍を置く/取ると鞍が付く/外れる。保存は BDS と同じ ChestItems・Chested。
//!   飼い慣らしたロバ・ラバ・ラマにチェストを持って触るとチェストが付く。壊れる・死ぬと中身を落とす。
//!
//! - 馬の鎧: 馬の持ち物の 1 番（HorseEquip 1・ChestItems 1。BDS と同じ）か、鎧を持って触る。見ている人へ MobArmorEquipment の体の場所。
//!   防御点（革 3・銅 4・鉄 5・金 7・ダイヤ 11・ネザライト 19）でダメージを減らす（Java の式・頑丈さ 0。落下・火・魔法は減らない）。
//! - ラマのじゅうたん: 飼い慣らしたラマにじゅうたんを持って触る（decor・KaroDecor で保存）。見た目だけ。
//!
//! 未: リードで柵につなぐ・ラマの子の強さを親から決める。

use super::defs::{Brain, Control, VehicleKind};
use super::{send_to, Mob, Mobs};
use crate::game::entities::Entities;
use crate::game::items::{Rng, Stack};
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared, State};
use crate::nethernet::server::ConnId;
use crate::proto::packets as pk;
use std::collections::HashMap;

/// プレイヤーの目から体の下までの分（席の位置に足す）
pub const RIDER_EYE: f32 = 1.22;

/// 席（乗り物から見た差・向きの固定・向きを回す角度）。差はクライアントへ送る SetActorData 56 の値（プレイヤーの位置＝目の高さ）。
/// i = 乗った順（0 = 操る人）。席は今の人数で選ぶ（defs::RideDef::seat_for。BDS 1.26.70.3 と同じ）。
/// 合う席が無ければ BDS と同じく [0, 0, 0]・固定なし（3 席の試験の 3 人目で見た）
pub fn seat_info(m: &Mob, i: usize) -> ([f32; 3], Option<f32>, Option<f32>) {
    let n = m.seated().max(i + 1);
    let seat = m.def().ride.as_ref().and_then(|r| r.seat_for(i, n));
    let s = seat.map(|s| s.pos).unwrap_or([0.0; 3]);
    let k = m.scale();
    ([s[0] * k, s[1] * k + RIDER_EYE, s[2] * k], seat.and_then(|s| s.lock), seat.and_then(|s| s.rotate))
}

/// 乗ったときに決めた席（Session.body.riding の差）が rideable の何番目の席か（Java の席の見えない台。java/ents.rs）
pub fn seat_index(m: &Mob, off: [f32; 3]) -> Option<usize> {
    let k = m.scale();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    m.def().ride.as_ref()?.seats.iter().position(|s| near(s.pos[0] * k, off[0]) && near(s.pos[1] * k + RIDER_EYE, off[1]) && near(s.pos[2] * k, off[2]))
}

/// 席の位置（乗り物から見た差）
pub fn seat_local(m: &Mob, i: usize) -> [f32; 3] {
    seat_info(m, i).0
}

/// 乗り物から見た差（x = 左・z = 前）→ ワールドでの差。乗り物の向きで回す。
/// BDS 1.26.70.3 で測った（12/13）: 向き 30 度の汽車の席 [-0.5, 0.85, 1.6] の人を BDS は乗り物 + [-1.233, 2.07, 1.136] に置く
/// （x cos − z sin・x sin + z cos）。90 度で [-1.6, 2.07, -0.5]。向き 0 のボートの後ろの席 [-0.6, -0.2, 0] は + [-0.6, 1.02, 0]
/// （前は x を前後へ回していた）
pub fn rotate(m: &Mob, l: [f32; 3]) -> [f32; 3] {
    let (s, c) = m.yaw.to_radians().sin_cos();
    [l[0] * c - l[2] * s, l[1], l[0] * s + l[2] * c]
}

/// 席の、ワールドでの差（今の人数での i 番目の席）
pub fn seat_world(m: &Mob, i: usize) -> [f32; 3] {
    rotate(m, seat_local(m, i))
}

/// その人の席の、ワールドでの差（乗ったときに決めた席。降りた人がいても BDS は残った人の席を変えない）
pub fn seat_of(m: &Mob, s: &Session) -> [f32; 3] {
    match s.body.riding {
        Some((v, off, _)) if v == m.rid => rotate(m, off),
        _ => seat_world(m, 0),
    }
}

/// ラマの強さ（BDS の llama.json: 1〜3 が 32 ずつ・4 と 5 が 2 ずつ）。ラマでなければ 0
pub fn initial_strength(d: &super::defs::MobDef, rng: &mut Rng) -> u8 {
    if !matches!(d.id.as_str(), "minecraft:llama" | "minecraft:trader_llama") {
        return 0;
    }
    match (rng.f32() * 100.0) as u32 {
        0..32 => 1,
        32..64 => 2,
        64..96 => 3,
        96..98 => 4,
        _ => 5,
    }
}

/// 跳ぶ力（BDS の minecraft:horse.jump_strength。跳ばないモブは 0）
pub fn initial_jump_strength(d: &super::defs::MobDef, rng: &mut Rng) -> f32 {
    match d.id.as_str() {
        "minecraft:horse" | "minecraft:skeleton_horse" | "minecraft:zombie_horse" => 0.4 + rng.f32() * 0.6,
        "minecraft:donkey" | "minecraft:mule" => 0.5,
        // 行動パックのモブ: horse.jump_strength（value か range_min〜range_max）
        _ => match d.bpx.as_deref().and_then(|x| x.jump_strength) {
            Some((lo, hi)) if hi > lo => lo + rng.f32() * (hi - lo),
            Some((lo, _)) => lo,
            None => 0.0,
        },
    }
}

/// 跳ぶ力をためた tick → 力（Java の AbstractHorse と同じ）
pub fn jump_power(ticks: u16) -> f32 {
    let t = ticks as f32;
    if ticks < 10 {
        t * 0.1
    } else {
        0.8 + 2.0 / (t - 9.0) * 0.1
    }
}

/// 持ち物の大きさ（無ければ None）
pub fn inventory_size(m: &Mob) -> Option<usize> {
    match m.def().id.as_str() {
        "minecraft:chest_boat" | "minecraft:chest_minecart" => Some(27),
        "minecraft:hopper_minecart" => Some(5),
        "minecraft:horse" | "minecraft:zombie_horse" | "minecraft:nautilus" | "minecraft:zombie_nautilus" => Some(2),
        // BDS の骨の馬には持ち物が無い（乗って開くと自分の持ち物）。前の版で鞍・鎧を付けたものだけは、外せるように残す
        "minecraft:skeleton_horse" => (m.saddled || m.inv.as_ref().is_some_and(|v| v.iter().any(|x| x.is_some()))).then_some(2),
        "minecraft:camel" | "minecraft:camel_husk" => Some(1),
        "minecraft:donkey" | "minecraft:mule" => Some(if m.chested { 16 } else { 1 }),
        // ラマ: じゅうたん + 強さ 1 につき 3
        "minecraft:llama" | "minecraft:trader_llama" => Some(if m.chested { 1 + 3 * m.strength.clamp(1, 5) as usize } else { 1 }),
        // 独自エンティティの minecraft:inventory（MakeCountry の工業機械のコアなど。中身は inv に持ち、スクリプトから読み書きする）
        // strength があれば additional_slots_per_strength × 強さ を足す（BDS のラマと同じ: 強さ 3 × 3 枠）
        _ => m.def().inventory.as_ref().map(|i| i.0 + (i.5.max(0) * super::bp_parts::parts(m.def()).and_then(|p| p.strength).map_or(0, |s| s.0.max(0))) as usize),
    }
}

/// 馬の画面で開く動物の枠: (0 番に入る物, 1 番に入る鎧の名前の終わり)。BDS 1.26.70.3 の UpdateEquip で撮った（12/23）
pub fn mount_slots(id: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match id {
        "minecraft:horse" | "minecraft:zombie_horse" | "minecraft:skeleton_horse" => ("saddle", Some("_horse_armor")),
        "minecraft:nautilus" | "minecraft:zombie_nautilus" => ("saddle", Some("_nautilus_armor")),
        "minecraft:donkey" | "minecraft:mule" | "minecraft:camel" | "minecraft:camel_husk" => ("saddle", None),
        "minecraft:llama" | "minecraft:trader_llama" => ("carpet", None),
        _ => return None,
    })
}

/// 馬の画面の枠 slot に入れてよい物か（name は minecraft: 付きでもよい）
pub fn mount_accepts(id: &str, slot: usize, name: &str) -> bool {
    let n = name.trim_start_matches("minecraft:");
    match (slot, mount_slots(id)) {
        (0, Some(("carpet", _))) => n.ends_with("_carpet") && !n.ends_with("moss_carpet"),
        // 行動パックのモブも 0 番は鞍（前と同じ）
        (0, _) => n == "saddle",
        (1, Some((_, Some(armor)))) => n.ends_with(armor),
        _ => true,
    }
}

/// UpdateEquip（81）: 馬の画面を開く。BDS 1.26.70.3 は馬の仲間・ラクダ・オウムガイの持ち物を ContainerOpen ではなくこれで開き
/// （しゃがんで触っても、乗って持ち物を開いても同じ）、続けて InventoryContent を送る（12/23 に撮った）。
/// 窓の種類 12・大きさ 0・中身は枠ごとの「入れられる物」と空のときの絵。ラマのじゅうたんは中身の 0 番だが、ここでは 1 番と書かれる
fn update_equip(window: u8, uid: i64, id: &str) -> Vec<u8> {
    use crate::proto::nbt::{write_root, Compound, Enc, Value};
    let item = |n: &str| Value::Compound(Compound::new().with("Aux", Value::Short(32767)).with("Name", Value::String(format!("minecraft:{n}"))));
    let slot = |no: i32, icon: &str, ok: &[&str]| {
        let ok = ok.iter().map(|n| Value::Compound(Compound::new().with("slotItem", item(n)))).collect();
        Value::Compound(Compound::new().with("acceptedItems", Value::List(10, ok)).with("item", item(icon)).with("slotNumber", Value::Int(no)))
    };
    let mut slots = vec![];
    match mount_slots(id) {
        Some(("carpet", _)) => slots.push(slot(1, "carpet", &["carpet"])),
        m => {
            slots.push(slot(0, "saddle", &["saddle"]));
            match m.and_then(|x| x.1) {
                Some("_horse_armor") => slots.push(slot(1, "horsearmoriron", &["horsearmorleather", "horsearmoriron", "horsearmorgold", "horsearmordiamond", "copper_horse_armor", "netherite_horse_armor"])),
                Some(_) => slots.push(slot(1, "nautilusarmor", &["copper_nautilus_armor", "iron_nautilus_armor", "golden_nautilus_armor", "diamond_nautilus_armor", "netherite_nautilus_armor"])),
                None => {}
            }
        }
    }
    pk::packet(81, |w| {
        w.u8(window).u8(12).vari32(0).vari64(uid);
        write_root(w, Enc::Network, "", &Value::Compound(Compound::new().with("slots", Value::List(10, slots))));
    })
}

/// 開いた画面に出す中身（n 枠）。馬の仲間の 0 番は鞍の印・じゅうたん（Mob.saddled・decor）から作る
fn shown(m: &Mob, shared: &Shared, n: usize) -> Vec<Option<Stack>> {
    let mut v = m.inv.clone().unwrap_or_default();
    v.resize(n, None);
    if horse_like(m) && n > 0 {
        v[0] = match mount_slots(&m.def().id) {
            Some(("carpet", _)) => m.decor.clone(),
            _ if m.saddled => one(shared, "minecraft:saddle"),
            _ => None,
        };
    }
    v
}

/// ScriptAPI の minecraft:inventory を持つか（BDS 1.26.66: チェスト付きボートはある、チェストを付けていないロバは無い）。持つなら大きさ
pub fn script_inventory_size(m: &Mob) -> Option<usize> {
    if can_chest(m) && !m.chested {
        return None;
    }
    // 馬は飼いならす前は無い（BDS 1.26.70・資源4 で比べた 12/12。飼いならした後の値は未確認で 2 のまま）
    if is_horse(m) && !m.tamed {
        return None;
    }
    if let Some(v) = vanilla_script_inventory(m.def().id.as_str()) {
        return Some(v.0);
    }
    inventory_size(m)
}

/// 生まれつき懐いている（ラクダ・ラクダハスク・スケルトンホース。entities/*.json の元の成分に minecraft:is_tamed がある）:
/// 乗っても暴れず、懐かせる必要が無い。前は野生の馬と同じで、乗って 2〜5 秒で振り落とされていた
pub(crate) fn born_tame(d: &super::defs::MobDef) -> bool {
    matches!(d.id.as_str(), "minecraft:camel" | "minecraft:camel_husk" | "minecraft:skeleton_horse")
}

/// 鞍なしで操れる（スケルトンホース。元の成分に input_ground_controlled と can_power_jump がある）
fn bareback(d: &super::defs::MobDef) -> bool {
    d.id == "minecraft:skeleton_horse"
}

/// ラクダの仲間（跳ぶキーでダッシュする。camel.json・camel_husk.json の dash_action）
fn dashes(d: &super::defs::MobDef) -> bool {
    matches!(d.special, super::newmob::Special::Camel | super::newmob::Special::CamelHusk)
}

fn is_horse(m: &Mob) -> bool {
    matches!(m.def().id.as_str(), "minecraft:horse" | "minecraft:skeleton_horse" | "minecraft:zombie_horse")
}

/// BDS 1.26.70 で生まれたときから minecraft:inventory を持つバニラ（大きさ・種類・private）。12/12 に資源4 で測った
pub fn vanilla_script_inventory(id: &str) -> Option<(usize, &'static str, bool)> {
    Some(match id {
        "minecraft:villager" | "minecraft:villager_v2" => (8, "none", true),
        "minecraft:piglin" => (8, "none", false),
        "minecraft:camel" | "minecraft:camel_husk" => (5, "horse", false),
        "minecraft:allay" => (1, "none", false),
        "minecraft:panda" => (1, "none", true),
        "minecraft:command_block_minecart" => (1, "minecart_command_block", false),
        _ => return None,
    })
}

/// ScriptAPI の EntityInventoryComponent に見せる中身（大きさ・種類・飼い主だけ・private・読むだけ・追加の枠）
pub fn script_inventory_meta(m: &Mob) -> Option<(usize, String, bool, bool, bool, i32)> {
    script_inventory_size(m)?;
    if let Some((n, t, p)) = vanilla_script_inventory(m.def().id.as_str()) {
        return Some((n, t.to_string(), false, p, false, 0));
    }
    m.def().inventory.clone()
}

/// チェストを付けられる（ロバ・ラバ・ラマ）
fn can_chest(m: &Mob) -> bool {
    matches!(m.def().id.as_str(), "minecraft:donkey" | "minecraft:mule" | "minecraft:llama" | "minecraft:trader_llama")
}

/// その人をこの乗り物から外す（席を空けるだけ。パケットは呼んだ側）。次に乗った人が操る人に繰り上がる。
pub fn forget_rider(m: &mut Mob, id: ConnId) {
    if let Some(i) = m.passengers.iter().position(|p| p.0 == id) {
        m.passengers.remove(i);
    } else if m.rider.is_some_and(|r| r.0 == id) {
        m.rider = if m.passengers.is_empty() { None } else { Some(m.passengers.remove(0)) };
        m.driven_at = 0;
    }
    m.meta_dirty = true;
}

/// その人が乗っているか（操る人・乗客）
pub fn rides(m: &Mob, id: ConnId) -> bool {
    m.people().any(|r| r.0 == id)
}

/// 乗っている人全員のつながり（SetActorLink）を見ている人へ送り直す。BDS 1.26.70.3（12/13 に撮った）は乗る人が増えた・
/// 降りたとき、残った全員の分を乗った順に送る（1 人目 = type 1 操る人、ほか = type 2 乗客。immediate なし・rider_initiated あり）
fn resend_links(m: &Mob, also: Option<ConnId>, out: &mut Outbox) {
    let links: Vec<Vec<u8>> = m.people().enumerate().map(|(i, (_, uid))| link_packets(m, uid as i64, if i == 0 { 1 } else { 2 })).collect();
    let mut to: Vec<ConnId> = m.viewers.iter().copied().collect();
    if let Some(a) = also.filter(|a| !to.contains(a)) {
        to.push(a);
    }
    for v in to {
        for l in &links {
            out.push(v, l.clone());
        }
    }
}

/// 乗っている全員の席を今の人数で決め直す（BDS: 乗る人が増えたときだけ。降りたときは決め直さない）
fn reseat(m: &Mob, sessions: &mut HashMap<ConnId, Session>) {
    let people: Vec<ConnId> = m.people().map(|p| p.0).collect();
    for (i, c) in people.into_iter().enumerate() {
        let (off, lock, rot) = seat_info(m, i);
        if let Some(s) = sessions.get_mut(&c) {
            s.body.riding = Some((m.rid, off, lock));
            s.body.riding_rot = rot;
        }
    }
}

/// 乗れる種類か（rideable の family_types。空なら誰でも）
fn family_ok(m: &Mob) -> bool {
    m.def().ride.as_ref().is_none_or(|r| r.families.is_empty() || r.families.iter().any(|f| f == "player"))
}

fn link_packets(m: &Mob, rider_uid: i64, ty: u8) -> Vec<u8> {
    pk::set_actor_link(m.rid as i64, rider_uid, ty, false, true)
}

/// 乗れるか（鞍・大人・席が空いている）
fn can_ride(m: &Mob) -> bool {
    let d = m.def();
    let Some(r) = d.ride.as_ref() else { return false };
    if m.rider.is_some() || m.dead.is_some() || m.is_baby() || !family_ok(m) {
        return false;
    }
    // モブで席が埋まっている（/ride でボートに乗せたゾンビ 2 体など）
    if m.seated() >= r.seat_count.max(1) {
        return false;
    }
    // ハッピーガストはハーネス・オウムガイは飼っていること（more.rs）
    if let Some(ok) = super::more::can_ride(m) {
        return ok;
    }
    match r.control {
        Control::Vehicle => true,
        // 野生の馬にも乗れる（懐かせる）。飼い慣らしたら鞍なしでも乗れる（動かせないだけ）
        Control::Ground => true,
        _ => !r.saddle || m.saddled,
    }
}

/// 乗る。乗ったら true。
pub fn mount(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, id: ConnId, target: u64, out: &mut Outbox, rng: &mut Rng) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    if s.dead || s.body.riding.is_some() || s.body.sneaking || s.game_mode == 6 {
        return false;
    }
    // karo.beforeEvents.entityMount（止めたら乗らない）
    if crate::script::kevents::wants(crate::script::kevents::K::MOUNT_B) {
        if let Some(m) = ents.mobs.list.get(&target) {
            if crate::script::kevents::mount_before(s, m) {
                return false;
            }
        }
    }
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    // 2 人目から（rideable の seat_count まで。汽車 6・ハッピーガスト 4・ボート/ラクダ 2）。席は乗った順に今の人数で選び直す（reseat）
    if m.rider.is_some() {
        let seats = m.def().ride.as_ref().map_or(1, |r| r.seat_count);
        if m.dead.is_some() || rides(m, id) || m.seated() >= seats || !family_ok(m) {
            return false;
        }
        let d2: f32 = (0..3).map(|i| (m.pos[i] - s.position[i]).powi(2)).sum();
        if d2 > 7.0 * 7.0 {
            return false;
        }
        m.passengers.push((id, s.runtime_id));
        m.meta_dirty = true;
        resend_links(m, Some(id), out);
        reseat(m, sessions);
        let w = seat_of(m, &sessions[&id]);
        let pos = m.pos;
        let n = m.rider_count();
        let s = sessions.get_mut(&id).unwrap();
        s.position = [pos[0] + w[0], pos[1] + w[1], pos[2] + w[2]];
        if super::dbg() {
            eprintln!("乗る: {} が {target} の {n} 人目の席に乗った {:?}", s.identity.display_name, s.body.riding);
        }
        return true;
    }
    if !can_ride(m) {
        return false;
    }
    // 近くにいること（7 ブロック）
    let d2: f32 = (0..3).map(|i| (m.pos[i] - s.position[i]).powi(2)).sum();
    if d2 > 7.0 * 7.0 {
        return false;
    }
    m.rider = Some((id, s.runtime_id));
    m.rider_seen = s.position;
    m.driven_at = 0;
    super::camel::mounted(m); // 座っているラクダは、乗るとすぐ立つ
    m.persistent = true;
    m.ai.goal = None;
    m.ai.path.clear();
    m.ai.target = None;
    m.meta_dirty = true;
    let d = m.def();
    // 行動パックのモブ（input_ground_controlled）は behavior.run_around_like_crazy があるときだけ暴れる（BDS の馬は run_around_like_crazy と tamemount）
    if d.ride.as_ref().is_some_and(|r| r.control == Control::Ground) && !m.tamed && !born_tame(d) && (d.custom.is_none() || d.bpx.as_deref().is_some_and(|x| x.goals.iter().any(|g| matches!(g.kind, crate::game::bp::entity::GoalKind::RunCrazy { .. })))) {
        // 暴れる（2〜5 秒）
        if m.temper == 0 {
            m.temper = rng.range(1, 100);
        }
        m.buck_at = m.age + rng.range(40, 100) as u64;
    }
    let (off, lock, rot) = seat_info(m, 0);
    let w = rotate(m, off);
    resend_links(m, Some(id), out);
    let pos = m.pos;
    let s = sessions.get_mut(&id).unwrap();
    s.body.riding = Some((target, off, lock));
    s.body.riding_rot = rot;
    s.position = [pos[0] + w[0], pos[1] + w[1], pos[2] + w[2]];
    if super::dbg() {
        eprintln!("乗る: {} が {} {target} に乗った", s.identity.display_name, d.id);
    }
    true
}

/// 降りる（乗り物の横へ）。
pub fn dismount(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) {
    dismount_in(&mut ents.mobs, sessions, id, out);
}

pub fn dismount_in(mobs: &mut Mobs, sessions: &mut HashMap<ConnId, Session>, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    let Some((rid, _, _)) = s.body.riding.take() else { return };
    s.body.riding_rot = None;
    let uid = s.runtime_id as i64;
    // 外すつながりは immediate あり（BDS 1.26.70.3）
    // （ハッピーガストから自分で降りたときは immediate なし）
    let ghast = mobs.list.get(&rid).is_some_and(|m| m.def().special == super::newmob::Special::HappyGhast);
    let link = pk::set_actor_link(rid as i64, uid, 0, !ghast, true);
    // 本人へは自分の列で送る（下の teleport も自分の列で、Outbox より先に届く）。前は Outbox で送っていて、
    // 「横へ動かす」が「降りた」より先に届き、乗ったままのクライアントが乗り物ごと空中へ動かした（12/21 Earth: 豚・牛を乗せたボート）
    s.queue(link.clone());
    if let Some(m) = mobs.list.get_mut(&rid) {
        let was_driver = m.rider.is_some_and(|r| r.0 == id);
        forget_rider(m, id);
        if was_driver && m.rider.is_none() {
            m.vel = [0.0, m.vel[1], 0.0];
        }
        for &v in &m.viewers {
            if v != id {
                out.push(v, link.clone());
            }
        }
        // 残った人のつながりを送り直す（次の人が type 1 = 操る人になる）。席は変えない（BDS は 56 を送り直さない）
        if m.rider.is_some() {
            resend_links(m, None, out);
        }
        let Some(s) = sessions.get_mut(&id) else { return };
        // 横（右側）へ降ろす。塞がっていても上へ
        let r = m.yaw.to_radians();
        let w = m.def().width.max(0.6) * 0.5 + 0.5;
        let mut p = [m.pos[0] + r.cos() * w, m.pos[1] + m.def().height.max(0.5) + 1.62, m.pos[2] + r.sin() * w];
        // クッションは真上へ（dismount_mode: on_top_center。BDS 1.26.70.3: 足もと = クッション + 0.274）
        if m.def().id == super::hanging::CUSHION {
            p = [m.pos[0], m.pos[1] + 0.274 + 1.62, m.pos[2]];
        }
        // ハッピーガストも真上へ（dismount_mode: on_top_center。BDS 1.26.70.3: 足もと = ガスト + 4.025。
        // https://minecraft.wiki/w/Happy_Ghast 「Dismounting a happy ghast places the player on top of it」）。
        // 上に人がいる間ガストは止まる（more.rs の ghast_tick）。前は横へ降ろし、地面まで落ちていた
        if ghast {
            p = [m.pos[0], m.pos[1] + m.def().height + 0.025 + 1.62, m.pos[2]];
        }
        // ボート: BDS 1.26.70.3 は降りた人を動かさない（MovePlayer を送らない。12/21 boat-1218 land-b）。
        // サーバーの位置も変えない（乗っていた位置 = クライアントの見ている位置。変えると次の入力との差で不正の検査が戻していた: land-k2 13.66）
        if m.def().vehicle == Some(super::defs::VehicleKind::Boat) {
            s.place_quiet(s.position);
            if super::dbg() {
                eprintln!("降りる: {} が {} {rid} から降りた（動かさない）", s.identity.display_name, m.def().id);
            }
            return;
        }
        s.teleport(p);
        if ghast {
            // #1545「降りると一瞬落ちる動きが入る」への手当て（本物のクライアントでは確かめていない）。
            // 立てる印は同じ tick に付ける。前は次の tick で、届くまでの間、本人の画面では足もとに立てる物が無かった
            super::more::ghast_hold(m, true, out);
            // on_passenger_dismount: ここを家にする。最後の 1 人なら、ゴーグルを上げる音（detach。BDS 1.26.70.3 は降りた 2〜3 tick 後・足もと）
            super::fly::settle(m);
            if m.rider.is_none() {
                m.ai.x.fly.detach_at = m.age + 2;
            }
            // BDS 1.26.70.3（12/23 par/bp/KaroGhB・KaroGhC）は、上へ動かした tick に「動き 0・地面の上」も送る。前は送っていなかった。
            // BDS の順番は 動かす → 外す → これ。ここでは 外す → 動かす → これ（乗ったまま動かすと、クライアントが乗り物ごと動かしたことがある。上の説明）
            if s.dim_changing.is_none() {
                s.queue(crate::proto::packets_cmd::correct_player_move(p, [0.0; 3], 0.0, 0.0, true, s.client_tick));
            }
        }
        if super::dbg() {
            eprintln!("降りる: {} が {} {rid} から降りた {:?}", s.identity.display_name, m.def().id, p);
        }
    }
}

/// クライアントが乗り物を動かした（MoveActorAbsolute）。
pub fn client_move(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, id: ConnId, rid: u64, pos: [f32; 3], yaw: f32, out: &mut Outbox) {
    let Some(m) = ents.mobs.list.get_mut(&rid) else { return };
    if m.rider.map(|r| r.0) != Some(id) {
        return;
    }
    // 豚・ストライダー（釣り竿で操る）とトロッコはサーバーが動かす。クライアントからの位置は受けない
    if !client_drives(m.def()) {
        return;
    }
    // 大きく飛ぶ動きは受けない（1 回 10 ブロックまで）
    let d2: f32 = (0..3).map(|i| (m.pos[i] - pos[i]).powi(2)).sum();
    if d2 > 100.0 {
        return;
    }
    m.pos = pos;
    m.yaw = yaw;
    m.head_yaw = yaw;
    m.vel = [0.0; 3];
    m.driven_at = m.age.max(1);
    m.sent_pos = pos;
    let p = m.move_packet(false);
    for &v in &m.viewers {
        if v != id {
            out.push(v, p.clone());
        }
    }
    if let Some(s) = sessions.get_mut(&id) {
        let off = seat_of(m, s);
        s.position = [pos[0] + off[0], pos[1] + off[1], pos[2] + off[2]];
    }
}

/// 乗っている乗り物を動かす（モブの tick の前に。考え・体の動きより先）。
pub fn tick(m: &mut Mobs, shared: &Shared, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox, rng: &mut Rng) {
    let ids: Vec<u64> = m.list.values().filter(|x| x.rider.is_some()).map(|x| x.rid).collect();
    let mut off = vec![];
    // 乗り物を予測しているクライアントの人の位置（乗り物 + 席）
    let mut eyes: Vec<(ConnId, [f32; 3])> = vec![];
    for rid in ids {
        // 乗り物の次元で動かす（地形・配る先。src/game/dim.rs）
        let _dim = crate::game::dim::enter(m.list[&rid].dim);
        let (rider, d) = {
            let x = &m.list[&rid];
            (x.rider, x.def())
        };
        let Some((cid, _)) = rider else { continue };
        if m.list[&rid].dead.is_some() {
            off.extend(m.list[&rid].people().map(|p| p.0));
            continue;
        }
        // 乗客が抜けた・死んだ
        let pas: Vec<(ConnId, u64)> = m.list[&rid].passengers.clone();
        for (pid, puid) in pas {
            match sessions.get(&pid) {
                Some(p) if p.state == State::InGame && !p.dead => {}
                Some(_) => off.push(pid),
                None => {
                    let x = m.list.get_mut(&rid).unwrap();
                    x.passengers.retain(|p| p.0 != pid);
                    x.meta_dirty = true;
                    send_to(out, &x.viewers, &pk::set_actor_link(rid as i64, puid as i64, 0, true, true));
                }
            }
        }
        let Some(s) = sessions.get(&cid).filter(|s| s.state == State::InGame && !s.dead) else {
            // 抜けた・死んだ: 外す
            if sessions.contains_key(&cid) {
                off.push(cid);
            } else if let Some(x) = m.list.get_mut(&rid) {
                let uid = x.rider.take().map(|r| r.1 as i64).unwrap_or(0);
                // 次の人が操る人に
                if !x.passengers.is_empty() {
                    x.rider = Some(x.passengers.remove(0));
                }
                x.meta_dirty = true;
                send_to(out, &x.viewers, &pk::set_actor_link(rid as i64, uid, 0, true, true));
                if x.rider.is_some() {
                    resend_links(x, None, out);
                }
            }
            continue;
        };
        let (cpos, yaw, pitch, mv, held, flags) = (s.client_pos, s.yaw, s.pitch, s.move_vec, s.inv.held().map(|h| shared.tables.name(h.id).to_string()), s.input_flags);
        // クライアントが乗り物を予測している: cpos は乗り物の位置そのもの（session.rs の PlayerAuthInput）
        let predicted = s.vehicle_predicted;
        let drv_seat = s.body.riding.filter(|r| r.0 == rid).map(|r| r.1);
        let water = {
            let p = m.list[&rid].pos;
            let t = m.terrain_in(crate::game::dim::current());
            // ボートは体の底（位置 − 0.375）で見る（浮いているボートの位置は水面の上なので、位置で見ると陸の速さになっていた）
            super::physics::in_water(t, shared, p, d.height.max(0.5)) || (d.vehicle == Some(VehicleKind::Boat) && super::hull::water_top(t, shared, p).is_some())
        };
        let lava = matches!(d.ride.as_ref().map(|r| &r.control), Some(Control::Item(_))) && {
            let p = m.list[&rid].pos;
            let t = m.terrain_in(crate::game::dim::current());
            // 溶岩の面で上下に揺れるので、足元の少し下も見る
            super::physics::in_lava(t, shared, p) || super::physics::in_lava(t, shared, [p[0], p[1] - 0.5, p[2]])
        };
        let x = m.list.get_mut(&rid).unwrap();
        // 野生の馬が暴れる
        if x.buck_at > 0 && x.age >= x.buck_at {
            x.buck_at = 0;
            if rng.range(0, 99) < x.temper && crate::script::events::tamed_before(x, Some(s)) {
                x.tamed = true;
                x.owner = Some(s.runtime_id as i64);
                x.meta_dirty = true;
                crate::script::events::tamed(x, Some(s));
                send_to(out, &x.viewers, &pk::actor_event(rid, 7, 0));
                if super::dbg() {
                    eprintln!("乗る: {} {rid} が懐いた", d.id);
                }
            } else {
                x.temper = (x.temper + 5).min(100);
                send_to(out, &x.viewers, &pk::actor_event(rid, 6, 0));
                off.push(cid);
                continue;
            }
        }
        // ラクダのダッシュ（跳ぶキーを押した: 2.75 秒おき。dash_action の horizontal_momentum 20・vertical 0.6）
        if dashes(d) && x.saddled {
            let jumping = flags & ((1u128 << pk::input::JUMPING) | (1u128 << 3)) != 0;
            if jumping && x.jump_hold == 0 && x.age >= x.ai.x.cd {
                x.ai.x.cd = x.age + 55;
                let a = yaw.to_radians();
                let h = (20.0 * d.speed).min(1.8);
                x.vel = [-a.sin() * h, 0.6, a.cos() * h];
                x.on_ground = false;
                x.ai.x.hi |= 1 << (super::newmob::F_DASH_TIMEOUT - 64);
                x.meta_dirty = true;
                send_to(out, &x.viewers, &pk::set_actor_motion(rid, x.vel, 0));
                if super::dbg() {
                    eprintln!("乗る: ラクダ {rid} のダッシュ");
                }
            }
            x.jump_hold = jumping as u16;
        }
        // オウムガイのダッシュ（跳ぶキー: dash_action。水中 154・陸 42・2 秒おき。more2.rs）
        if matches!(d.special, super::newmob::Special::Nautilus | super::newmob::Special::ZombieNautilus) && x.saddled {
            let jumping = flags & ((1u128 << pk::input::JUMPING) | (1u128 << 3)) != 0;
            if jumping && x.jump_hold == 0 && super::more2::nautilus_dash(x, yaw, water) {
                send_to(out, &x.viewers, &pk::set_actor_motion(rid, x.vel, 0));
                if super::dbg() {
                    eprintln!("乗る: オウムガイ {rid} のダッシュ（水中 {water}）");
                }
            }
            x.jump_hold = jumping as u16;
        }
        // 行動パックの dash_action: 跳ぶキーで向きへ飛び出す（オウムガイと同じ式: 横×速さ/20・1.8 まで）
        if let Some((h, vy, cd, under)) = d.bpx.as_deref().and_then(|b| b.dash) {
            let jumping = flags & ((1u128 << pk::input::JUMPING) | (1u128 << 3)) != 0;
            let ready = x.bpx.as_ref().is_none_or(|s| x.age >= s.dash_at);
            if jumping && x.jump_hold == 0 && ready && (under || !water) {
                let a = yaw.to_radians();
                let sp = (h * d.speed / 20.0).min(1.8);
                x.vel = [-a.sin() * sp, vy, a.cos() * sp];
                x.on_ground = false;
                x.bpx.get_or_insert_with(Default::default).dash_at = x.age + cd as u64;
                send_to(out, &x.viewers, &pk::set_actor_motion(rid, x.vel, 0));
            }
            x.jump_hold = jumping as u16;
        }
        // クライアントが自分の位置を動かしてきたら、乗り物をそこへ（実機の予測）
        let moved: f32 = (0..3).map(|i| (cpos[i] - x.rider_seen[i]).powi(2)).sum();
        x.rider_seen = cpos;
        // 豚・ストライダーはサーバーが動かす（BDS 1.26.70.3: 乗った人の位置は豚に付いてくるだけ。
        // それを「クライアントが動かした」と取ると、遅れた位置へ豚を戻し続けて少しも進まず、乗っている人へ豚の動きも送らなくなっていた）
        // トロッコもサーバーが動かす（#1588 12/20 資源2: 人が乗ったトロッコが止まったり動いたりし、前へ押せず、パワードレールで速くならない）。
        // 乗った人のクライアントは、サーバーが送ったトロッコの動きに付いて自分の位置を送ってくる。それを「クライアントが動かした」と取り、
        // 毎回トロッコを遅れた位置へ戻して速さを 0 にし、10 tick はレールの動き（cart.rs）も押す入力も止め、本人へ動きを送るのもやめていた。
        // トロッコの動きはサーバーが決める（minecraft.wiki「Minecart」: 乗った人は前へ押すだけ・速さはレールと坂とパワードレール）
        let server_drive = !client_drives(d);
        if server_drive {
            x.driven_at = 0;
            // 乗り物を予測しているクライアント（印 ClientPredictedVehicle）でも、人の位置は 乗り物 + 席 にする
            if predicted && d.vehicle == Some(VehicleKind::Minecart) {
                let o = rotate(x, drv_seat.unwrap_or_else(|| seat_local(x, 0)));
                eyes.push((cid, [x.pos[0] + o[0], x.pos[1] + o[1], x.pos[2] + o[2]]));
            }
        }
        if super::dbg() && x.age % 20 == 0 {
            eprintln!("乗る: {} {rid} 入力 {mv:?}・向き {yaw:.0}・人の位置の動き {moved:.4}・動かした時刻 {}", d.id, x.driven_at);
        }
        if !server_drive && moved > 0.0001 && moved < 100.0 {
            let o = rotate(x, drv_seat.unwrap_or_else(|| seat_local(x, 0)));
            if predicted {
                x.pos = cpos;
                eyes.push((cid, [cpos[0] + o[0], cpos[1] + o[1], cpos[2] + o[2]]));
            } else {
                x.pos = [cpos[0] - o[0], cpos[1] - o[1], cpos[2] - o[2]];
            }
            x.vel = [0.0; 3];
            x.driven_at = x.age.max(1);
            continue;
        }
        if x.driven_at > 0 && x.age < x.driven_at + 10 {
            continue;
        }
        // 釣り竿のブーストが終わった: 速さの属性を元へ（走る印は flags が毎 tick 見る）
        if x.item_boost.0 > 0 && x.age >= x.item_boost.0 {
            x.item_boost = (0, 1.0);
            send_to(out, &x.viewers, &boost_attr(x, false));
        }
        // サーバーが動かす
        let r = d.ride.as_ref().unwrap();
        let fwd = mv[1].clamp(-1.0, 1.0);
        let side = mv[0].clamp(-1.0, 1.0);
        match (&r.control, d.vehicle) {
            (Control::Vehicle, Some(VehicleKind::Boat)) => {
                // 左右で向きを変え、前後で進む
                x.yaw -= side * 4.0;
                let sp = if water { 0.3 } else { 0.06 };
                let a = x.yaw.to_radians();
                if fwd.abs() > 0.01 {
                    x.vel[0] = -a.sin() * sp * fwd;
                    x.vel[2] = a.cos() * sp * fwd;
                }
            }
            (Control::Vehicle, Some(VehicleKind::Minecart)) => {
                // 前へ押す（見ている向き。cart.rs がレールの向きに直し、止まりかけのときだけ使う）
                if fwd > 0.01 {
                    let a = yaw.to_radians();
                    x.cart_push = [-a.sin() * 0.1, a.cos() * 0.1];
                }
            }
            // 行動パックのモブは input_ground_controlled だけで動かせる（鞍・懐きは要らない）
            (Control::Ground, _) if d.custom.is_some() || ((x.tamed || born_tame(d)) && (x.saddled || bareback(d))) => {
                walk(x, yaw, fwd, side, x.move_speed.unwrap_or(d.speed) * 1.2);
                // 跳ぶ: 押している間ためて、離したら跳ぶ（ジャンプのキー = Jumping 6・JumpDown 3）
                let jumping = flags & ((1u128 << pk::input::JUMPING) | (1u128 << 3)) != 0;
                let charge = d.custom.is_none() || d.bpx.as_deref().is_some_and(|b| b.power_jump == Some(true));
                if dashes(d) {
                    // ダッシュは上で
                } else if !charge {
                    // 行動パックのモブで can_power_jump が無い: ためずに押したら跳ぶ（horse.jump_strength の強さ）
                    if jumping && x.on_ground && x.jump_strength > 0.0 {
                        x.vel[1] = x.jump_strength;
                        x.on_ground = false;
                    }
                } else if jumping && x.jump_strength > 0.0 {
                    x.jump_hold = x.jump_hold.saturating_add(1).min(40);
                } else if x.jump_hold > 0 {
                    let power = jump_power(x.jump_hold);
                    x.jump_hold = 0;
                    if x.on_ground && power > 0.0 {
                        let a = x.yaw.to_radians();
                        x.vel[1] = x.jump_strength * power;
                        x.vel[0] += -a.sin() * 0.4 * power;
                        x.vel[2] += a.cos() * 0.4 * power;
                        x.on_ground = false;
                        if super::dbg() {
                            eprintln!("乗る: {} {rid} が跳んだ（力 {power:.2}・上へ {:.2}）", d.id, x.vel[1]);
                        }
                    }
                }
            }
            // ハッピーガスト: 向き（上下も）へ飛ぶ・跳ぶキーで上へ（free_camera_controlled・vertical_movement_action）
            (Control::None, _) if d.special == super::newmob::Special::HappyGhast && x.decor.is_some() => {
                let up = flags & ((1u128 << pk::input::JUMPING) | (1u128 << 3)) != 0;
                super::more2::ghast_drive(x, yaw, pitch, fwd, side, up);
            }
            (Control::Item(item), _) if held.as_deref() == Some(item.as_str()) && x.saddled => {
                // boostable の間は速い（行動パック）
                let b = x.bpx.as_ref().filter(|s| x.age < s.boost.0).map_or(1.0, |s| s.boost.1) * if x.age < x.item_boost.0 { x.item_boost.1 } else { 1.0 };
                // 体は乗った人の向きへ 1 tick 5 度まで回る（BDS 1.26.70.3: 90 度の向き替えに 20 tick ほど）
                let turn = ((yaw - x.yaw + 540.0).rem_euclid(360.0) - 180.0).clamp(-5.0, 5.0);
                let to = x.yaw + turn;
                // 溶岩の上のストライダーは速い（BDS 1.26.70.3: movement 0.16 で 1 tick 0.1856）
                let k = if lava { ITEM_RIDE_SPEED_LAVA } else { ITEM_RIDE_SPEED };
                walk(x, to, 1.0, 0.0, x.move_speed.unwrap_or(d.speed) * k * b)
            }
            _ => {}
        }
    }
    for (cid, p) in eyes {
        if let Some(s) = sessions.get_mut(&cid) {
            s.position = p;
        }
    }
    for cid in off {
        dismount_in(m, sessions, cid, out);
    }
}

/// バニラの豚・ストライダーのブースト: boostable の 1.35（足す）と走りの 0.3（掛ける）で movement × 2.35 × 1.3（BDS 1.26.70.3: 豚 0.25 → 0.7638）
const VANILLA_BOOST: f32 = 2.35 * 1.3;

/// 釣り竿のブーストの間の速さの属性（終わったら元へ）
fn boost_attr(x: &Mob, on: bool) -> Vec<u8> {
    let base = x.move_speed.unwrap_or(x.def().speed);
    let v = if on { base * x.item_boost.1 } else { base };
    pk::update_attributes(x.rid, &[pk::Attr { name: "minecraft:movement", min: 0.0, max: f32::MAX, value: v, default: base }], 0)
}

/// 釣り竿で操るモブの 1 tick の進み ÷ movement（BDS 1.26.70.3 の豚: movement 0.25 で 1 tick 0.1377）
const ITEM_RIDE_SPEED: f32 = 0.551;
/// 溶岩の上のストライダー（BDS 1.26.70.3: movement 0.16 で 1 tick 0.1856）
const ITEM_RIDE_SPEED_LAVA: f32 = 1.16;

fn r_control(d: &super::defs::MobDef) -> Option<&Control> {
    d.ride.as_ref().map(|r| &r.control)
}

/// クライアントが送る位置を乗り物の位置として受けるか（ボート・馬など）。
/// 豚・ストライダー（item_controllable）とトロッコ（レールの上はサーバーが動かす・#1588）は受けない。
/// ハッピーガストも受けない: BDS 1.26.70.3 は、乗った人の位置が 0.5 以上ずれていても（ClientPredictedVehicle の印つきでも）直さず、入力だけで動かし、
/// 乗っている本人へも毎 tick MoveActorDelta を送る（12/23）。前は、付いてきただけの人の位置を「クライアントが動かした」と取り、
/// そのたびに速さを 0 にして 10 tick 止めていた（一瞬動いては止まる）
fn client_drives(d: &super::defs::MobDef) -> bool {
    !matches!(r_control(d), Some(Control::Item(_))) && d.vehicle != Some(VehicleKind::Minecart) && d.special != super::newmob::Special::HappyGhast
}

/// サーバーが動かす乗り物（豚・ストライダー: item_controllable）
pub fn server_driven(m: &Mob) -> bool {
    matches!(r_control(m.def()), Some(Control::Item(_)))
}

/// 乗った人の向きへ歩く（馬・ブタ）。
fn walk(x: &mut Mob, yaw: f32, fwd: f32, side: f32, speed: f32) {
    x.yaw = yaw;
    x.head_yaw = yaw;
    let a = yaw.to_radians();
    let (f, sd) = ([-a.sin(), a.cos()], [a.cos(), a.sin()]);
    let v = [f[0] * fwd + sd[0] * side, f[1] * fwd + sd[1] * side];
    let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if l < 0.01 {
        return;
    }
    x.vel[0] = v[0] / l * speed;
    x.vel[2] = v[1] / l * speed;
    if x.on_ground {
        x.ai.jump_cd = 0;
    }
}

/// 乗っている人の位置を乗り物に合わせる（モブの tick の後）。乗り物が消えた人は降ろす。
pub fn follow(m: &Mobs, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    for (&id, s) in sessions.iter_mut() {
        if let Some((rid, _, _)) = s.body.riding {
            // ブロックに乗っている人の見えない座席は、モブではない（block_seat.rs）
            if s.block_seat.as_ref().is_some_and(|b| b.ent == rid) {
                continue;
            }
            if !m.list.get(&rid).is_some_and(|x| rides(x, id)) {
                s.body.riding = None;
                out.push(id, pk::set_actor_link(rid as i64, s.runtime_id as i64, 0, false, true));
            }
        }
    }
    for x in m.list.values() {
        let Some((cid, _)) = x.rider else { continue };
        // 乗客はいつもサーバーが席へ置く（乗ったときに決めた席）
        for &(pid, _) in &x.passengers {
            if let Some(s) = sessions.get_mut(&pid) {
                let o = seat_of(x, s);
                s.position = [x.pos[0] + o[0], x.pos[1] + o[1], x.pos[2] + o[2]];
            }
        }
        if x.driven_at > 0 && x.age < x.driven_at + 10 {
            continue;
        }
        if let Some(s) = sessions.get_mut(&cid) {
            let o = seat_of(x, s);
            s.position = [x.pos[0] + o[0], x.pos[1] + o[1], x.pos[2] + o[2]];
        }
    }
}

/// ボート・トロッコ・スポーンエッグを置く（ブロックをクリックしたとき。blocks/mod.rs の use_on から）。置いたら true。
#[allow(clippy::too_many_arguments)]
pub fn place_item(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, pos: [i32; 3], face: u8, h: &Stack, out: &mut Outbox) -> bool {
    let name = shared.tables.name(h.id).to_string();
    let n = name.trim_start_matches("minecraft:");
    let Some(s) = sessions.get(&id) else { return false };
    let yaw = s.yaw;
    let side = crate::game::blocks::place::side(pos, face);
    let w = shared.world();
    let clicked = w.and_then(|w| w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block)).unwrap_or(shared.air);
    let clicked_name = shared.blocks.by_hash(clicked).map(|b| b.name.as_str()).unwrap_or("");
    let (def_name, at, variant) = if let Some(wood) = n.strip_suffix("_chest_boat") {
        ("minecraft:chest_boat", boat_spot(pos, side, clicked_name), boat_variant(wood))
    } else if let Some(wood) = n.strip_suffix("_boat").or_else(|| n.strip_suffix("_raft")) {
        ("minecraft:boat", boat_spot(pos, side, clicked_name), boat_variant(wood))
    } else if matches!(n, "minecart" | "chest_minecart" | "hopper_minecart" | "tnt_minecart" | "command_block_minecart") {
        // レールの上だけ（坂は高さを合わせる。cart.rs）
        let Some(at) = super::cart::place_spot(&mut ents.mobs, shared, pos) else { return false };
        if occupied(&ents.mobs, at) {
            return true;
        }
        let def: &'static str = match n {
            "chest_minecart" => "minecraft:chest_minecart",
            "hopper_minecart" => "minecraft:hopper_minecart",
            "tnt_minecart" => "minecraft:tnt_minecart",
            "command_block_minecart" => "minecraft:command_block_minecart",
            _ => "minecraft:minecart",
        };
        let _ = clicked_name;
        (def, at, 0)
    } else if n == "end_crystal" {
        // エンドクリスタル（黒曜石・岩盤の上。dragon.rs）
        return super::dragon::place_crystal(ents, sessions, shared, id, pos, out);
    } else if n == "painting" {
        // 絵画（壁の横の面。置ける大きさからでたらめに。hanging.rs）
        let gm = s.game_mode;
        if !super::hanging::place_painting(ents, sessions, shared, id, pos, face, out) {
            return false;
        }
        if gm != 1 {
            super::life::use_held(sessions, shared, id, None, out);
        }
        return true;
    } else if n == "armor_stand" {
        // 防具立て（クリックした面の外。置いた人の方を向く・45 度刻み）
        let Some(def) = super::tables().find("minecraft:armor_stand") else { return false };
        let at = [side[0] as f32 + 0.5, side[1] as f32, side[2] as f32 + 0.5];
        // その場所にもう防具立て・トロッコなどがあれば置かない（12/12 資源4: 長押しで 1 か所に何個も置けた）
        if occupied(&ents.mobs, at) {
            return true;
        }
        let rid = ents.mobs.spawn(shared, def, at, super::armor_stand::place_yaw(yaw), true);
        out.broadcast(sessions, &crate::proto::packets::level_event(1063, at, 0), None);
        if super::dbg() {
            eprintln!("置く: 防具立て {rid} {at:?} 向き {}", super::armor_stand::place_yaw(yaw));
        }
        if s.game_mode != 1 {
            super::life::use_held(sessions, shared, id, None, out);
        }
        return true;
    } else if let Some(v) = super::hanging::cushion_variant(n) {
        // クッション（1.26.70。ブロックの上の面だけ。hanging.rs）
        return super::hanging::place_cushion(ents, sessions, shared, id, pos, face, v, out);
    } else if let Some(mob) = n.strip_suffix("_spawn_egg") {
        // スポーンエッグ（クリックした面の外）
        let t = super::tables();
        let Some(def) = super::egg_def(mob) else { return false };
        let at = [side[0] as f32 + 0.5, side[1] as f32, side[2] as f32 + 0.5];
        // karo の entitySpawn（before）: 取消すると出さない（卵は減らない。script/kevents_dmg.rs）
        if crate::script::kevents_dmg::spawn_before(def, at, s.dim, "SpawnEgg") {
            return true;
        }
        let rid = ents.mobs.spawn(shared, def, at, yaw + 180.0, true);
        let d = &t.defs[def];
        // 出た音は目の高さ（BDS 1.26.70.3: アレイ +0.51・コウモリ +0.765・ゾンビ +1.615 = 高さ × 0.85。12/10 までは鳴らしていなかった）
        let eye = [at[0], at[1] + d.height * super::defs::head_rate(&d.id), at[2]];
        let snd = super::sound_packet("spawn", eye, -1, &d.id, ents.mobs.list.get(&rid).is_some_and(|m| m.is_baby()), rid as i64);
        out.broadcast(sessions, &snd, None);
        if s.game_mode != 1 {
            super::life::use_held(sessions, shared, id, None, out);
        }
        return true;
    } else if let Some(ent) = crate::game::bp::item::get(&name).and_then(|x| x.place_entity.as_ref().map(|e| (e, &x.place_on))) {
        // 行動パックの entity_placer（use_on があればそのブロックの上だけ）
        if !ent.1.is_empty() && !ent.1.iter().any(|b| b == clicked_name) {
            return false;
        }
        let t = super::tables();
        let Some(def) = t.find(ent.0) else { return false };
        ents.mobs.spawn_ex(shared, def, [side[0] as f32 + 0.5, side[1] as f32, side[2] as f32 + 0.5], yaw + 180.0, true, Some("minecraft:entity_spawned"));
        if s.game_mode != 1 {
            super::life::use_held(sessions, shared, id, None, out);
        }
        return true;
    } else {
        return false;
    };
    let Some(def) = super::tables().find(def_name) else { return false };
    let rid = ents.mobs.spawn(shared, def, at, yaw, true);
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        m.variant = variant;
    }
    if super::dbg() {
        eprintln!("置く: {def_name} {rid} {at:?}");
    }
    if s.game_mode != 1 {
        super::life::use_held(sessions, shared, id, None, out);
    }
    true
}

fn boat_spot(pos: [i32; 3], side: [i32; 3], clicked: &str) -> [f32; 3] {
    if clicked.ends_with("water") {
        [pos[0] as f32 + 0.5, pos[1] as f32 + 0.9, pos[2] as f32 + 0.5]
    } else {
        [side[0] as f32 + 0.5, side[1] as f32, side[2] as f32 + 0.5]
    }
}

/// ボートの木の種類 → Variant（BDS: oak 0・spruce 1・birch 2・jungle 3・acacia 4・dark_oak 5・mangrove 6・bamboo 7・cherry 8・pale_oak 9）
pub fn boat_variant(wood: &str) -> i32 {
    ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "bamboo", "cherry", "pale_oak"].iter().position(|w| *w == wood).unwrap_or(0) as i32
}

/// 壊れた乗り物が落とす物
pub fn vehicle_drop(m: &Mob) -> Option<String> {
    let d = m.def();
    match d.vehicle? {
        // 付きのトロッコはそのまま（BDS と同じ。中身は drop_contents）。コマンドブロック付きだけは素のトロッコ（BDS 1.26.70.3。12/10）
        VehicleKind::Minecart if d.id == "minecraft:command_block_minecart" => Some("minecraft:minecart".into()),
        VehicleKind::Minecart => Some(d.id.clone()),
        VehicleKind::Boat => {
            let woods = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "bamboo", "cherry", "pale_oak"];
            let w = woods.get(m.variant as usize).copied().unwrap_or("oak");
            let chest = if d.id == "minecraft:chest_boat" { "_chest" } else { "" };
            Some(if w == "bamboo" { format!("minecraft:bamboo{chest}_raft") } else { format!("minecraft:{w}{chest}_boat") })
        }
    }
}

/// 野生（手なずけ前）の馬・ロバ・ラバ・ラマに、食べ物や鞍を持って触った。乗らずに済ませたら true。
/// BDS 1.26.70.3 で測った: 食べ物（tamemount の feed_items）は 1 つ減って気性が上がる。鞍・馬鎧（auto_reject_items）は
/// 暴れる（音 mad）だけ。素手やほかの物なら乗る（false）。
pub fn feed_wild(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let Some(h) = s.inv.held() else { return false };
    let item = shared.tables.name(h.id).trim_start_matches("minecraft:").to_string();
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    let d = m.def();
    if m.dead.is_some() || m.tamed || m.is_baby() || d.custom.is_some() {
        return false;
    }
    let llama = matches!(d.id.as_str(), "minecraft:llama" | "minecraft:trader_llama");
    let horse = matches!(d.id.as_str(), "minecraft:horse" | "minecraft:donkey" | "minecraft:mule" | "minecraft:zombie_horse");
    // 気性の上がり方（horse.json・llama.json の temper_mod）
    let gain = match (item.as_str(), horse, llama) {
        ("wheat" | "sugar" | "apple" | "carrot", true, _) => 3,
        ("golden_carrot", true, _) => 5,
        ("golden_apple" | "enchanted_golden_apple", true, _) => 10,
        ("wheat", _, true) => 3,
        ("hay_block", _, true) => 6,
        _ => 0,
    };
    if gain > 0 {
        m.temper = (m.temper + gain).min(100);
        super::life::use_held(sessions, shared, id, None, out);
        return true;
    }
    if horse && (item == "saddle" || item.ends_with("_horse_armor")) {
        // 自分がリードで引いている相手なら、先にリードが外れる（BDS 1.26.70.3 12/24 bp/KaroEqL。前は引いたまま変わらなかった）
        if m.leash.is_some_and(|l| l.0 == id) {
            return super::life::leash_interact(ents, sessions, shared, id, target, true, out);
        }
        send_to(out, &m.viewers, &super::said(m, "mad", m.eye()));
        return true;
    }
    false
}

pub fn is_vehicle(m: &Mob) -> bool {
    m.def().brain == Brain::Vehicle
}

/// 馬の形の持ち物か（0 番が鞍の場所）
fn horse_like(m: &Mob) -> bool {
    inventory_size(m).is_some() && m.def().vehicle.is_none()
}

fn one(shared: &Shared, name: &str) -> Option<Stack> {
    let info = shared.tables.by_name(name)?;
    Some(Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 })
}

/// しゃがんで、鞍・チェスト・体の物（鎧・じゅうたん）を持って馬の仲間に触った: 付けずに画面を開く。開けたら true。
/// BDS 1.26.70.3 で馬・ロバ・ラマ・ラクダ・オウムガイを測った（12/23）。食べ物・リード・名札は画面より先に使う
/// （ここでは扱わない。素手やほかの物は interact_inventory が開く）
pub fn sneak_open(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id).filter(|s| s.body.sneaking) else { return false };
    let Some(h) = s.inv.held().map(|h| shared.tables.name(h.id).to_string()) else { return false };
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    let mid = &m.def().id;
    if mount_slots(mid).is_none() || !(h == "minecraft:saddle" || h == "minecraft:chest" || fits_body(mid, &h)) {
        return false;
    }
    release_or_open(ents, sessions, shared, id, target, out)
}

/// しゃがんで触って持ち物を開く。自分がリードで引いている相手なら、画面は出ずにリードが外れる（もう一度触ると開く。
/// BDS 1.26.70.3 で馬・ロバに鞍・石を持って測った 12/23 bp/KaroEqW。前は引いたまま画面が開いた）
fn release_or_open(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    super::life::leash_interact(ents, sessions, shared, id, target, true, out) || open_inventory(ents, sessions, shared, id, target, out)
}

/// 触る: ロバ・ラバ・ラマにチェストを付ける／しゃがんで持ち物を開く。何かしたら true。
pub fn interact_inventory(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(s) = sessions.get(&id) else { return false };
    let sneaking = s.body.sneaking;
    let held = s.inv.held().map(|h| shared.tables.name(h.id).to_string());
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() || m.is_baby() {
        return false;
    }
    // チェストを付ける（飼い慣らしたロバ・ラバ・ラマ）
    if held.as_deref() == Some("minecraft:chest") && can_chest(m) && m.tamed && !m.chested {
        m.chested = true;
        m.persistent = true;
        m.meta_dirty = true;
        if let Some(inv) = m.inv.as_mut() {
            let n = inv.len().max(16);
            inv.resize(n, None);
        }
        send_to(out, &m.viewers, &super::said(m, "armor.equip_generic", m.center()));
        if super::dbg() {
            eprintln!("持ち物: {} {target} にチェストを付けた", m.def().id);
        }
        super::life::use_held(sessions, shared, id, None, out);
        return true;
    }
    // 馬の鎧・ラマのじゅうたんを持って触る → 付ける（空いているときだけ）
    if let Some(h) = held.as_deref() {
        if m.tamed && !sneaking && fits_body(&m.def().id, h) && body_item(m).is_none() {
            let Some(st) = sessions.get(&id).and_then(|s| s.inv.held().cloned()) else { return false };
            if !put_body(m, &st, &shared.tables, out) {
                return false;
            }
            if super::dbg() {
                eprintln!("持ち物: {} {target} に {h} を付けた", m.def().id);
            }
            super::life::use_held(sessions, shared, id, None, out);
            return true;
        }
    }
    // チェスト・ホッパー付きトロッコはしゃがまなくても開く
    let cart = m.def().vehicle == Some(VehicleKind::Minecart);
    if !sneaking && !cart {
        return false;
    }
    release_or_open(ents, sessions, shared, id, target, out)
}

/// 乗っている動物・乗り物の持ち物を開く（Java は乗っている間の持ち物キーでこれを開く。しゃがむと降りるので、しゃがみは見ない）。
/// 馬の仲間は飼い慣らしてから（Java の AbstractHorse.openCustomInventoryScreen と同じ）
pub fn open_ridden_inventory(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) -> bool {
    let Some(rid) = sessions.get(&id).and_then(|s| s.body.riding).map(|r| r.0) else { return false };
    open_inventory(ents, sessions, shared, id, rid, out)
}

/// モブ・乗り物の持ち物を開く（ContainerOpen と中身。開けたら true）
fn open_inventory(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    let Some(m) = ents.mobs.list.get_mut(&target) else { return false };
    if m.dead.is_some() || m.is_baby() {
        return false;
    }
    let Some(n) = inventory_size(m) else { return false };
    let horse = horse_like(m);
    // ラクダは手なずけが無い（BDS は大人ならそのまま開く）
    if horse && !m.tamed && !born_tame(m.def()) {
        return false;
    }
    // 前の画面が閉じ切っていない: 何もしない（false だと、鞍を付ける・リードを外すなど、ほかの触り方へ進む）
    if !crate::game::blocks::ready_screen_for(shared, sessions, id, out) {
        return true;
    }
    // karo の containerOpen（担当 B。src/script/kevents_cont.rs）: 止めたら開かない
    if crate::script::kevents_cont::entity_open_before(&sessions[&id], m) {
        return true;
    }
    let items = shown(m, shared, n);
    // 枠の数だけは用意する（多く入っている分は残す）
    let v = m.inv.get_or_insert_with(Vec::new);
    v.resize(v.len().max(n), None);
    m.persistent = true;
    let seen = shown(m, shared, n);
    // 窓の種類: 馬の仲間 12・ホッパー付きトロッコ 8（ホッパー）・チェスト付きトロッコ/チェスト付きボート 0（ふつうの入れ物）。
    // BDS 1.26.70.3 で開いて測った（12/18 #1574。tools の boatprobe）。前は protocol の MINECART_CHEST 10・MINECART_HOPPER 11・
    // CHEST_BOAT 34 を送っていて、本物のクライアントは画面を開かなかった（偽クライアントは種類を見ないので開けた）
    let ty = match m.def().id.as_str() {
        _ if horse => 12,
        "minecraft:hopper_minecart" => 8,
        _ => 0,
    };
    let pos = [m.pos[0].floor() as i32, m.pos[1].floor() as i32, m.pos[2].floor() as i32];
    let window = shared.bw().lock().unwrap().window();
    let s = sessions.get_mut(&id).unwrap();
    s.inv.opened = Some(vec![None; n]);
    for (i, it) in items.into_iter().enumerate() {
        s.inv.set(crate::game::inventory::Inv::Opened, i, it);
    }
    s.inv.horse = horse;
    s.inv.opened_id = m.def().id.clone();
    s.entity_inv = Some((target, window));
    s.entity_seen = seen;
    crate::script::events::entity_container(s, m, true);
    crate::script::kevents_cont::entity_open_after(s, m);
    if mount_slots(&m.def().id).is_some() {
        out.push(id, update_equip(window, target as i64, &m.def().id));
    } else {
        out.push(id, pk::container_open(window, ty, pos, target as i64));
    }
    out.push(id, crate::game::inventory::inventory_content(window as u32, s.inv.opened.as_ref().unwrap(), &shared.tables));
    if super::dbg() {
        eprintln!("持ち物: {} が {target} の持ち物を開いた（{n} 個・窓 {window}）", s.identity.display_name);
    }
    true
}

/// モブの持ち物を、開いている人の画面へ合わせる（ホッパーが出し入れした・スクリプトが変えた・ほかの人が動かした）。except の人には
/// 送らない（その人が動かした本人）。前に合わせたとき（entity_seen）から変わった枠だけ写す
pub fn sync_viewers(m: &Mob, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, except: Option<ConnId>, out: &mut Outbox) {
    for (&id, s) in sessions.iter_mut().filter(|(_, s)| s.container.is_none()) {
        let Some((_, w)) = s.entity_inv.filter(|e| e.0 == m.rid) else { continue };
        let Some(n) = s.inv.opened.as_ref().map(|o| o.len()) else { continue };
        let want = shown(m, shared, n);
        if want == s.entity_seen {
            continue;
        }
        if Some(id) != except {
            for i in 0..n {
                if s.entity_seen.get(i) == Some(&want[i]) {
                    continue;
                }
                let now = want[i].as_ref().filter(|x| !x.is_empty());
                let same = match (now, s.inv.opened.as_ref().and_then(|o| o[i].as_ref())) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.same_to_client(b),
                    _ => false,
                };
                if !same {
                    s.inv.set(crate::game::inventory::Inv::Opened, i, now.cloned());
                    let now = s.inv.opened.as_ref().and_then(|o| o[i].clone());
                    out.push(id, crate::game::inventory::inventory_slot(w as u32, i as u32, &now, &shared.tables));
                }
            }
        }
        s.entity_seen = want;
    }
}

/// 開いているモブの持ち物の画面を、全員ぶん合わせる。相手がもういない（死んだ・消えた・チャンクごと外れた）ときは画面を空にして、
/// 閉じるまで出し入れを断る（opened を None にする。窓は閉じない。BDS 1.26.70.3 も窓は閉じず、中身だけ空にして要求を断る。12/23）。
/// main.rs が 1 周の終わりに毎回呼ぶ
pub fn sync_open(m: &super::Mobs, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox) {
    let open: std::collections::BTreeSet<u64> = sessions.values().filter(|s| s.inv.opened.is_some() && s.container.is_none()).filter_map(|s| s.entity_inv.map(|e| e.0)).collect();
    for rid in open {
        if let Some(x) = m.list.get(&rid).filter(|x| x.dead.is_none()) {
            sync_viewers(x, sessions, shared, None, out);
            continue;
        }
        for (&id, s) in sessions.iter_mut().filter(|(_, s)| s.container.is_none()) {
            let Some((_, w)) = s.entity_inv.filter(|e| e.0 == rid) else { continue };
            for (i, x) in s.inv.opened.take().unwrap_or_default().iter().enumerate() {
                if x.is_some() {
                    out.push(id, crate::game::inventory::inventory_slot(w as u32, i as u32, &None, &shared.tables));
                }
            }
            s.entity_seen.clear();
        }
    }
}

/// モブ・乗り物の持ち物を開いた扱いを終わらせる（中身は動かすたびにモブへ戻してあるので、ここでは書かない）。
/// 閉じた知らせが届かないまま別の画面を開くとき、2 つの画面が同じ中身（inv.opened）を指さないようにする
/// （tell = 閉じる合図を送る）
pub fn end_entity_screen(s: &mut Session, id: ConnId, out: &mut Outbox, tell: bool) {
    let Some((_, w)) = s.entity_inv.take() else { return };
    s.entity_seen.clear();
    s.inv.horse = false;
    if s.container.is_none() {
        s.inv.opened = None;
        s.inv.opened_id.clear();
    }
    if tell {
        s.closing_sent(w);
        out.push(id, pk::container_close(w, 0, true));
    }
}

/// 1 人のパケットを処理したすぐあと: 動かした中身をモブへ戻し、ほかに開いている人の画面へ写す
pub fn commit_open(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    use crate::game::session::Event;
    let Some(s) = sessions.get_mut(&id).filter(|s| s.entity_inv.is_some()) else { return };
    let n = s.events.len();
    s.events.retain(|e| !matches!(e, Event::EntityInv(false)));
    if s.events.len() != n {
        inventory_changed(ents, sessions, shared, id, false, out);
    }
}

/// 開いている持ち物が変わった・閉じた: モブへ戻す（馬は 0 番の鞍で鞍を付け外し）。
pub fn inventory_changed(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, closed: bool, out: &mut Outbox) {
    let Some(s) = sessions.get_mut(&id) else { return };
    let Some((rid, _)) = s.entity_inv else { return };
    // ブロックの入れ物を開いている: inv.opened はそちらの中身なので、モブへ書かない
    if s.container.is_some() {
        s.entity_inv = None;
        s.entity_seen.clear();
        s.inv.horse = false;
        return;
    }
    let items = s.inv.opened.clone();
    if closed {
        s.entity_inv = None;
        s.entity_seen.clear();
        s.inv.opened = None;
        s.inv.horse = false;
        s.inv.opened_id.clear();
    }
    let Some(m) = ents.mobs.list.get_mut(&rid) else { return };
    if closed {
        if let Some(s) = sessions.get(&id) {
            crate::script::events::entity_container(s, m, false);
        }
    }
    // 死んだ相手には戻さない（中身はもう落ちている）
    if m.dead.is_some() {
        return;
    }
    let Some(mut items) = items else { return };
    let body_before = body_item(m);
    if horse_like(m) {
        let top = items[0].take();
        let llama = matches!(mount_slots(&m.def().id), Some(("carpet", _)));
        if llama {
            m.decor = top.clone();
        }
        let saddle = top.is_some_and(|x| shared.tables.name(x.id) == "minecraft:saddle");
        if !llama && saddle != m.saddled {
            m.saddled = saddle;
            m.meta_dirty = true;
            if saddle {
                send_to(out, &m.viewers, &super::said(m, "saddle", m.center()));
            }
        }
    }
    // 画面に出ない分（script の見る枠はもっと多い・前の版のラマの 15 枠）は残す
    let mut all = m.inv.take().unwrap_or_default();
    items.extend(all.drain(items.len().min(all.len())..));
    m.inv = Some(items);
    m.persistent = true;
    // 同じ持ち物を開いているほかの人の画面も合わせる
    sync_viewers(m, sessions, shared, Some(id), out);
    // 馬の鎧の場所（1 番）が変わった → 見ている人へ
    let body = body_item(m);
    refresh_body(m, &shared.tables);
    if body.as_ref().map(|x| (x.id, x.count)) != body_before.as_ref().map(|x| (x.id, x.count)) {
        send_to(out, &m.viewers, &body_packet(m, &shared.tables));
    }
    if super::dbg() {
        let n = m.inv.as_ref().map(|v| v.iter().filter(|x| x.is_some()).count()).unwrap_or(0);
        eprintln!("持ち物: {rid} の中身 {n} 個（鞍 {}）{}", m.saddled, if closed { "・閉じた" } else { "" });
    }
}

/// 死ぬ・壊れるとき: 持ち物とチェストを落とす（鞍は mod.rs の on_death が落とす）。
pub fn drop_contents(m: &mut Mob, shared: &Shared, ents: &mut Entities, sessions: &HashMap<ConnId, Session>, out: &mut Outbox) {
    let horse = horse_like(m);
    let c = m.center();
    let mut drops: Vec<Stack> = m.inv.take().unwrap_or_default().into_iter().enumerate().filter(|(i, _)| !(horse && *i == 0)).filter_map(|(_, x)| x).collect();
    if m.chested {
        m.chested = false;
        drops.extend(one(shared, "minecraft:chest"));
    }
    drops.extend(m.decor.take());
    for st in drops {
        ents.spawn_item(shared, sessions, out, st, c, [0.0, 0.2, 0.0], 10);
    }
}

/// 体に着けている物（馬の鎧 = 持ち物の 1 番・ラマのじゅうたん）
pub fn body_item(m: &Mob) -> Option<Stack> {
    match m.def().id.as_str() {
        "minecraft:horse" | "minecraft:zombie_horse" | "minecraft:nautilus" | "minecraft:zombie_nautilus" => m.inv.as_ref().and_then(|v| v.get(1).cloned().flatten()),
        "minecraft:llama" | "minecraft:trader_llama" | "minecraft:wolf" | "minecraft:happy_ghast" => m.decor.clone(),
        _ => None,
    }
}

/// MobArmorEquipment（体の場所）
pub fn body_packet(m: &Mob, t: &crate::game::items::Tables) -> Vec<u8> {
    crate::game::inventory::mob_armor_body(m.rid, &body_item(m), t)
}

/// 手に持って触ると体に着けられる物か（馬の鎧・オウムガイの鎧・ラマのじゅうたん）
fn fits_body(id: &str, name: &str) -> bool {
    match mount_slots(id) {
        Some(("carpet", _)) => mount_accepts(id, 0, name),
        Some((_, Some(_))) if id != "minecraft:skeleton_horse" => mount_accepts(id, 1, name),
        _ => false,
    }
}

/// 馬の鎧・オウムガイの鎧の防御点（Java/Bedrock: 革 3・銅 4・鉄 5・金 7・ダイヤ 11・ネザライト 19。minecraft.wiki「Horse Armor」「Nautilus Armor」）
pub fn armor_points_of(name: &str) -> f32 {
    match name.trim_start_matches("minecraft:").replace("_nautilus_", "_horse_").as_str() {
        "leather_horse_armor" => 3.0,
        "copper_horse_armor" => 4.0,
        "iron_horse_armor" => 5.0,
        "golden_horse_armor" => 7.0,
        "diamond_horse_armor" => 11.0,
        "netherite_horse_armor" => 19.0,
        _ => 0.0,
    }
}

/// 鎧でダメージを減らす（Java の式・頑丈さ 0: max(点/5, 点 − ダメージ/2) を 20 まで、1/25 ずつ）。
/// 落下・火・魔法などは減らさない。
pub fn armor_reduce(m: &Mob, dmg: f32, cause: &str) -> f32 {
    if !crate::game::survival::cause_armour(cause) {
        return dmg;
    }
    armor_formula(dmg, m.body_pts)
}

/// 馬の鎧・ラマのじゅうたんを 1 つ付ける（触る・ディスペンサー共通。飼い慣らしていて空いているときだけ）
pub fn put_body(m: &mut Mob, st: &Stack, t: &crate::game::items::Tables, out: &mut Outbox) -> bool {
    let name = t.name(st.id);
    let horse = mount_slots(&m.def().id).is_some_and(|x| x.1.is_some());
    if m.dead.is_some() || m.is_baby() || !m.tamed || body_item(m).is_some() || !fits_body(&m.def().id, name) {
        return false;
    }
    let mut one = st.clone();
    one.count = 1;
    one.stack_id = 0;
    if horse {
        let inv = m.inv.get_or_insert_with(|| vec![None; 2]);
        inv.resize(inv.len().max(2), None);
        inv[1] = Some(one);
    } else {
        m.decor = Some(one);
    }
    m.persistent = true;
    refresh_body(m, t);
    send_to(out, &m.viewers, &body_packet(m, t));
    // BDS 1.26.70.3: 馬鎧・ラマのカーペットは armor と armor.equip_generic の 2 つ
    send_to(out, &m.viewers, &super::said(m, "armor", m.center()));
    send_to(out, &m.viewers, &super::said(m, "armor.equip_generic", m.center()));
    true
}

/// 体に着けた物が変わった: 防御点を覚え直す
pub fn refresh_body(m: &mut Mob, t: &crate::game::items::Tables) {
    m.body_pts = body_item(m).map(|s| armor_points_of(t.name(s.id))).unwrap_or(0.0);
}

pub fn armor_formula(dmg: f32, pts: f32) -> f32 {
    if pts <= 0.0 {
        return dmg;
    }
    let eff = (pts / 5.0).max(pts - dmg / 2.0).min(20.0);
    dmg * (1.0 - eff / 25.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jump_powers() {
        assert_eq!(jump_power(0), 0.0);
        assert!((jump_power(5) - 0.5).abs() < 1e-6);
        assert!((jump_power(10) - 1.0).abs() < 1e-6);
        assert!(jump_power(30) < 0.82);
    }

    #[test]
    fn horse_armor() {
        assert_eq!(armor_formula(10.0, 0.0), 10.0);
        // ダイヤ 11 点・10 ダメージ → max(2.2, 6) = 6 → 10 × 0.76
        assert!((armor_formula(10.0, 11.0) - 7.6).abs() < 1e-4);
        assert!(armor_formula(4.0, 3.0) < 4.0);
        assert_eq!(armor_points_of("minecraft:iron_horse_armor"), 5.0);
    }

    /// #1588: トロッコ・豚・ストライダーは乗った人の送る位置で動かさない。ボート・馬は受ける
    #[test]
    fn who_follows_client_position() {
        let t = super::super::defs::MobTables::load();
        let d = |n: &str| &t.defs[t.find(n).unwrap()];
        for n in ["minecart", "chest_minecart", "hopper_minecart", "tnt_minecart", "pig", "strider", "happy_ghast"] {
            assert!(!client_drives(d(n)), "{n} はサーバーが動かす");
        }
        for n in ["boat", "horse"] {
            assert!(client_drives(d(n)), "{n} はクライアントの位置を受ける");
        }
    }

    use crate::game::inventory::{self as gi, Action, Inv, Request, Slot};

    fn all_of(s: &Session) -> u32 {
        [&s.inv.main, &s.inv.ui].into_iter().flatten().flatten().map(|x| x.count as u32).sum()
    }
    fn in_mob(e: &Entities, rid: u64) -> u32 {
        e.mobs.list.get(&rid).and_then(|m| m.inv.as_ref()).map_or(0, |v| v.iter().flatten().map(|x| x.count as u32).sum())
    }
    /// 開いた枠 a の n 個を手元の枠 b へ（put なら逆）
    fn mv(ss: &mut HashMap<ConnId, Session>, sh: &Shared, id: ConnId, req: i32, n: u8, a: u8, b: u8, put: bool) {
        let s = ss.get_mut(&id).unwrap();
        let at = |s: &Session, i: Inv, c: u8, k: u8| Slot { container: c, dyn_id: None, slot: k, stack_id: s.inv.slots(i).get(k as usize).and_then(|x| x.as_ref()).map_or(0, |x| x.stack_id) };
        let (o, m) = (at(s, Inv::Opened, gi::cid::LEVEL_ENTITY, a), at(s, Inv::Main, gi::cid::INVENTORY, b));
        let (src, dst) = if put { (m, o) } else { (o, m) };
        s.run_requests(&[Request { id: req, actions: vec![Action::Place { count: n, src, dst }], filters: vec![] }], sh);
    }

    /// 開いている相手が無くなったら画面の中身を空にし、出し入れを断る。何人で開いても合計は変わらない
    #[test]
    fn open_screen_follows_the_mob() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        for name in ["chest_minecart", "hopper_minecart", "chest_boat", "donkey", "llama"] {
            for how in ["死", "消"] {
                let (mut ents, mut out) = (Entities::default(), Outbox::new());
                let mut ss: HashMap<ConnId, Session> = HashMap::new();
                let (p, q): (ConnId, ConnId) = (1, 2);
                for id in [p, q] {
                    let mut s = Session::new(id as u64 + 100, [0.0; 3]);
                    s.state = crate::game::session::State::InGame;
                    ss.insert(id, s);
                }
                let rid = ents.mobs.spawn(&sh, super::super::tables().find(&format!("minecraft:{name}")).unwrap(), [0.5, 64.0, 0.5], 0.0, true);
                let m = ents.mobs.list.get_mut(&rid).unwrap();
                m.baby_ticks = 0;
                m.tamed = true;
                m.chested = can_chest(m);
                let mut st = one(&sh, "minecraft:stone").unwrap();
                st.count = 7;
                m.inv = Some(vec![None, Some(st)]);
                for id in [p, q] {
                    assert!(open_inventory(&mut ents, &mut ss, &sh, id, rid, &mut out), "{name} が開かない");
                }
                let total = |e: &Entities, ss: &HashMap<ConnId, Session>| in_mob(e, rid) + ss.values().map(all_of).sum::<u32>();
                // 2 人が続けて同じ枠を動かす
                for id in [p, q] {
                    mv(&mut ss, &sh, id, -1, 7, 1, 9, false);
                    commit_open(&mut ents, &mut ss, &sh, id, &mut out);
                }
                assert_eq!((all_of(&ss[&p]), all_of(&ss[&q]), in_mob(&ents, rid)), (7, 0, 0), "{name}");
                // 5 個もどす → もう 1 人が 2 個取る
                mv(&mut ss, &sh, p, -3, 5, 1, 9, true);
                commit_open(&mut ents, &mut ss, &sh, p, &mut out);
                assert_eq!((all_of(&ss[&p]), in_mob(&ents, rid)), (2, 5), "{name}");
                mv(&mut ss, &sh, q, -3, 2, 1, 9, false);
                commit_open(&mut ents, &mut ss, &sh, q, &mut out);
                assert_eq!((all_of(&ss[&q]), in_mob(&ents, rid), total(&ents, &ss)), (2, 3, 7), "{name}");
                // スクリプトなどが中身を変えた → 画面も変わる
                ents.mobs.list.get_mut(&rid).unwrap().inv.as_mut().unwrap()[1].as_mut().unwrap().count = 4;
                sync_open(&ents.mobs, &mut ss, &sh, &mut out);
                assert_eq!(ss[&p].inv.get(Inv::Opened, 1).map(|x| x.count), Some(4), "{name}");
                // カーソルの品は残る
                let mut c = one(&sh, "minecraft:stone").unwrap();
                c.count = 1;
                ss.get_mut(&p).unwrap().inv.set(Inv::Ui, 0, Some(c));
                if how == "死" {
                    let m = ents.mobs.list.get_mut(&rid).unwrap();
                    m.inv = None;
                    m.dead = Some(Default::default());
                } else {
                    ents.mobs.remove(&sh, rid, &mut out);
                }
                sync_open(&ents.mobs, &mut ss, &sh, &mut out);
                for id in [p, q] {
                    let had = all_of(&ss[&id]);
                    mv(&mut ss, &sh, id, -5, 4, 1, 10, false);
                    mv(&mut ss, &sh, id, -7, 1, 1, 9, true);
                    commit_open(&mut ents, &mut ss, &sh, id, &mut out);
                    inventory_changed(&mut ents, &mut ss, &sh, id, true, &mut out);
                    assert_eq!((all_of(&ss[&id]), in_mob(&ents, rid)), (had, 0), "{name} {how}");
                    assert!(ss[&id].entity_inv.is_none() && ss[&id].inv.opened.is_none());
                }
                assert_eq!(ss[&p].inv.get(Inv::Ui, 0).map(|x| x.count), Some(1), "カーソルの品");
            }
        }
    }

    /// 持ち物を開いた扱いのまま別の画面を開いても、2 つの中身は混ざらない
    #[test]
    fn stale_entity_screen_does_not_mix() {
        let _ = crate::data::vanilla();
        let sh = Shared::new(None, crate::config::Config::load(std::path::Path::new("")).unwrap());
        for ended in [true, false] {
            let (mut ents, mut out) = (Entities::default(), Outbox::new());
            let mut ss: HashMap<ConnId, Session> = HashMap::new();
            let id: ConnId = 1;
            let mut s = Session::new(101, [0.0; 3]);
            s.state = crate::game::session::State::InGame;
            ss.insert(id, s);
            let rid = ents.mobs.spawn(&sh, super::super::tables().find("minecraft:chest_minecart").unwrap(), [0.5, 64.0, 0.5], 0.0, true);
            let mut st = one(&sh, "minecraft:stone").unwrap();
            st.count = 7;
            ents.mobs.list.get_mut(&rid).unwrap().inv = Some(vec![None, Some(st.clone())]);
            assert!(open_inventory(&mut ents, &mut ss, &sh, id, rid, &mut out));
            // 閉じた知らせが無いまま、ブロックの入れ物（中身 3 個）の画面になる
            let s = ss.get_mut(&id).unwrap();
            if ended {
                end_entity_screen(s, id, &mut out, true);
                assert!(s.entity_inv.is_none() && s.inv.opened.is_none() && s.inv.opened_id.is_empty());
            }
            s.container = Some(crate::game::blocks::OpenRef { pos: [1, 64, 1], window: 9, ty: 0 });
            st.count = 3;
            s.inv.opened = Some(vec![Some(st), None]);
            let block = s.inv.opened.clone();
            for closed in [false, true] {
                sync_open(&ents.mobs, &mut ss, &sh, &mut out);
                inventory_changed(&mut ents, &mut ss, &sh, id, closed, &mut out);
            }
            assert_eq!(in_mob(&ents, rid), 7, "モブの中身は変わらない");
            assert!(ss[&id].inv.opened == block, "ブロックの中身も変わらない");
            assert!(ss[&id].entity_inv.is_none());
        }
    }

    #[test]
    fn boat_variants() {
        assert_eq!(boat_variant("oak"), 0);
        assert_eq!(boat_variant("cherry"), 8);
        assert_eq!(boat_variant("pale_oak"), 9);
    }
}

/// 乗る者の高さ（席の位置に足す分）。BDS 1.26.70.3 で全モブをボート・トロッコに /ride で乗せて測った（12/14）:
/// 大人のゾンビ・スケルトン・イリジャー・ピグリンの仲間は −0.5（人の形で座る）、ほかと子供は 0。
/// プレイヤーは +1.22（RIDER_EYE。位置が目の高さのため）
pub fn rider_height(x: &Mob) -> f32 {
    if x.is_baby() {
        return 0.0;
    }
    match x.def().id.strip_prefix("minecraft:").unwrap_or("") {
        "zombie" | "husk" | "drowned" | "frostbite" | "zombie_pigman" | "zombie_villager" | "zombie_villager_v2" | "skeleton" | "stray" | "bogged" | "parched" | "wither_skeleton"
        | "pillager" | "vindicator" | "evocation_illager" | "illusioner" | "piglin" | "piglin_brute" => -0.5,
        _ => 0.0,
    }
}

/// モブの乗った順の通し番号（ride_order）
static RIDE_ORDER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// モブに乗るモブ（襲撃のラヴェジャーに乗るピリジャー・ヴィンディケーター・エヴォーカー。raid.rs）と、/ride・スクリプトで
/// ボート・トロッコ・馬などの rideable の乗り物に乗ったモブ。毎 tick、乗っているモブだけ。
/// 乗っている方は乗り物の席に置き、乗り物が見えている人へ SetActorLink を 1 回送る。乗り物が死んだ・消えたら降りる（0 = 外す）。
///
/// rideable の乗り物（BDS 1.26.70.3 で測った 12/14）: 席は人と同じ選び方（defs::RideDef::seat_for）で、人のあとに乗った順。
/// 見た目の 56 = 席の位置 × 大きさ + 乗る者の高さ（rider_height）、57/58 = lock_rider_rotation（無ければ 181）、
/// 59/60 = rotate_rider_by（ボートの 2 人乗りの席は乗る者の仲間で −90 か 0）。位置 = 乗り物の位置 + 席（乗り物の向きで回す）。
/// つながりは 1 人目 type 1・ほか type 2（immediate なし・rider_initiated あり）。乗る者のフラグ 2（乗っている）は BDS も立てない。
/// 前は席を送らず、位置も乗り物の高さの 0.75 上だったので、ボートのゾンビが前の縁に沈んで見えた（12/14 Earth）。
/// ボートに乗れないモブ（BDS 1.26.70.3: /ride でも乗らない。12/14 に撮った）
pub fn boat_refuses(id: &str) -> bool {
    matches!(
        id,
        "minecraft:cod" | "minecraft:salmon" | "minecraft:pufferfish" | "minecraft:tropicalfish" | "minecraft:squid" | "minecraft:glow_squid" | "minecraft:dolphin" | "minecraft:nautilus" | "minecraft:zombie_nautilus" | "minecraft:warden" | "minecraft:creaking"
    )
}

/// 触れたモブを自分で乗せる席が空いているか
pub(super) fn takes(v: &Mob) -> bool {
    let d = v.def();
    v.dead.is_none() && v.health > 0.0 && v.mount.is_none() && matches!(d.vehicle, Some(VehicleKind::Boat | VehicleKind::Minecart)) && d.ride.as_ref().is_some_and(|r| v.seated() < r.seat_count.max(1))
}

/// 触れた乗り物に乗せられるモブか（出たばかりかは見ない）
pub(super) fn can_be_taken(x: &Mob) -> bool {
    let d = x.def();
    x.dead.is_none() && x.mount.is_none() && x.mob_riders == 0 && x.rider_count() == 0 && d.vehicle.is_none() && x.hang.is_none() && x.stand.is_none() && d.id != super::npc::ID && !boat_refuses(&d.id)
}

/// ボート・チェスト付きボート・トロッコが、ふれたモブを自分で乗せる（バニラの rideable の pull_in_entities: true）。
/// BDS 1.26.70.3（12/14 に撮った）: 重なった・となりに来た牛/豚/ゾンビ/子供の牛はすぐ乗る・空きが無ければ乗らない・タラは乗らない・
/// 止まっているトロッコにも乗る。ボートは passenger_max_width 1.375 より太いモブは乗せない。
/// 人が漕いでいるボートも拾う（BDS 1.26.70.3 で測った: 人が乗ったボートに豚を重ねると乗り、人が前 0.2・豚が後ろ −0.6。
/// 12/20 boat-1218 bseat2.log。minecraft.wiki「Riding」も Bedrock は拾うと書く。前は Java と同じく拾わなかった）。乗せたあとの席・つながり・音は mob_riders。
pub fn pull_in(m: &mut Mobs) {
    const CELL: f32 = 4.0;
    let vehicles: Vec<u64> = m
        .list
        .values()
        .filter(|v| takes(v))
        .map(|v| v.rid)
        .collect();
    if vehicles.is_empty() {
        return;
    }
    let cell = |dim: i32, x: f32, z: f32| (dim, (x / CELL).floor() as i32, (z / CELL).floor() as i32);
    let mut grid: HashMap<(i32, i32, i32), Vec<u64>> = HashMap::new();
    for x in m.list.values() {
        // 出たばかり（その tick）のモブは次の tick から（AddActor より先につながりが届かないように）
        if x.age < 2 || !can_be_taken(x) {
            continue;
        }
        grid.entry(cell(x.dim, x.pos[0], x.pos[2])).or_default().push(x.rid);
    }
    if grid.is_empty() {
        return;
    }
    for v in vehicles {
        let (vp, dim, hw, vh, boat, free) = {
            let vm = &m.list[&v];
            let d = vm.def();
            (vm.pos, vm.dim, vm.size().0 / 2.0, vm.size().1, d.vehicle == Some(VehicleKind::Boat), d.ride.as_ref().unwrap().seat_count.max(1) - vm.seated())
        };
        let (_, cx, cz) = cell(dim, vp[0], vp[2]);
        let mut took = 0;
        'cells: for gx in cx - 1..=cx + 1 {
            for gz in cz - 1..=cz + 1 {
                let Some(list) = grid.get(&(dim, gx, gz)) else { continue };
                for &r in list {
                    if took >= free {
                        break 'cells;
                    }
                    let Some(x) = m.list.get(&r) else { continue };
                    if x.mount.is_some() {
                        continue;
                    }
                    let (w, h) = x.size();
                    if boat && w > 1.375 {
                        continue;
                    }
                    // ふれている（Java と同じく横に 0.2 広げた箱）
                    let reach = hw + w / 2.0 + 0.2;
                    if (x.pos[0] - vp[0]).abs() >= reach || (x.pos[2] - vp[2]).abs() >= reach || x.pos[1] >= vp[1] + vh || vp[1] >= x.pos[1] + h {
                        continue;
                    }
                    let x = m.list.get_mut(&r).unwrap();
                    x.mount = Some(v);
                    took += 1;
                }
            }
        }
    }
}

pub fn mob_riders(m: &mut Mobs, sessions: &mut HashMap<ConnId, Session>, out: &mut Outbox) {
    // 1 回で見る: 降りたモブ（/ride stop_riding・cmd_extra::unlink は mount だけ外す）・乗っているモブ・前の tick にモブが乗っていた乗り物
    let mut gone: Vec<u64> = Vec::new();
    let mut riders: Vec<(u64, u64)> = Vec::new();
    let mut had: Vec<u64> = Vec::new();
    for x in m.list.values_mut() {
        if x.mob_riders > 0 {
            had.push(x.rid);
        }
        if x.mount.is_some() {
            if x.ai.ride_order == 0 {
                x.ai.ride_order = RIDE_ORDER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            riders.push((x.ai.ride_order, x.rid));
        } else if x.ai.ride_seat.is_some() || x.ai.ride_order != 0 {
            gone.push(x.rid);
        }
    }
    if riders.is_empty() && gone.is_empty() && had.is_empty() {
        return;
    }
    for r in gone {
        let x = m.list.get_mut(&r).unwrap();
        if x.ai.jockey == 0 {
            x.ai.jockey_seat = None; // クモの騎手（下）
        }
        x.ai.ride_seat = None;
        x.ai.ride_order = 0;
        x.ai.ride_link = 0;
        x.meta_dirty = true;
    }
    riders.sort_unstable();
    // 乗り物ごとの、乗っているモブ（乗った順）。数が増えたら、乗っている人の席を今の人数で決め直す（BDS は増えたときだけ）
    let mut by_vehicle: HashMap<u64, Vec<u64>> = HashMap::new();
    for &(_, r) in &riders {
        let x = &m.list[&r];
        let v = x.mount.unwrap();
        if x.dead.is_none() && m.list.get(&v).is_some_and(|v| v.dead.is_none() && v.health > 0.0) {
            by_vehicle.entry(v).or_default().push(r);
        }
    }
    for v in had.into_iter().chain(by_vehicle.keys().copied().collect::<Vec<_>>()) {
        let Some(vm) = m.list.get_mut(&v) else { continue };
        let mobs_on: &[u64] = by_vehicle.get(&v).map_or(&[], |l| l.as_slice());
        let n = mobs_on.len().min(255) as u8;
        if n != vm.mob_riders {
            let more = n > vm.mob_riders;
            vm.mob_riders = n;
            // 乗った音（BDS 1.26.70.3: /ride でも自分で乗っても、乗り物の位置で mount）
            if more && vm.def().vehicle.is_some() && vm.def().ride.as_ref().is_some_and(|d| !d.seats.is_empty()) {
                send_to(out, &vm.viewers, &super::said(vm, "mount", vm.pos));
            }
            if more && vm.rider.is_some() {
                reseat(vm, sessions);
            }
        }
        // 並びが変わった（モブが乗った・降りた・人が乗り降りした）: 残った全員のつながりを、乗っている順に見ている人へ送り直す
        // （BDS 1.26.70.3: 乗る者が増えた・減ったとき、1 人目 type 1・ほか type 2 を全員分。12/14 に撮った）
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        vm.people().for_each(|p| p.1.hash(&mut h));
        mobs_on.hash(&mut h);
        let key = h.finish();
        if key == vm.link_roster {
            continue;
        }
        vm.link_roster = key;
        let np = vm.rider_count();
        if vm.def().ride.as_ref().is_none_or(|d| d.seats.is_empty()) || n + np as u8 == 0 {
            continue;
        }
        // ジョッキー（jockey.rs）・ラクダハスク（more.rs）は前のまま 1 体ずつ送る
        let vm = &m.list[&v];
        if mobs_on.iter().any(|r| m.list.get(r).is_some_and(|x| x.ai.jockey_seat.is_some() || super::more::seat(vm, x).is_some())) {
            continue;
        }
        let viewers: Vec<ConnId> = vm.viewers.iter().copied().collect();
        let mut pkts: Vec<Vec<u8>> = vm.people().enumerate().map(|(i, (_, uid))| link_packets(vm, uid as i64, if i == 0 { 1 } else { 2 })).collect();
        for (k, &r) in mobs_on.iter().enumerate() {
            let ty = if np + k == 0 { 1 } else { 2 };
            pkts.push(pk::set_actor_link(v as i64, r as i64, ty, false, true));
            if let Some(x) = m.list.get_mut(&r) {
                x.ai.ride_link = ty;
                x.mount_sent = viewers.iter().copied().filter(|c| x.viewers.contains(c)).collect();
            }
        }
        for c in viewers {
            for p in &pkts {
                out.push(c, p.clone());
            }
        }
    }
    for (_, r) in riders {
        let Some(v) = m.list.get(&r).and_then(|x| x.mount) else { continue };
        // クモの騎手の席（jockey.rs）。読み直しのあとも
        let spider = m.list.get(&v).zip(m.list.get(&r)).and_then(|(a, b)| super::jockey::spider_seat(&a.def().id, &b.def().id));
        if let Some(x) = m.list.get_mut(&r).filter(|x| spider.is_some() && x.ai.jockey_seat != spider) {
            x.ai.jockey_seat = spider;
            x.meta_dirty = true;
        }
        // ラクダハスクの席（前後 2 つ。more.rs）
        let husk = m.list.get(&v).zip(m.list.get(&r)).and_then(|(a, b)| super::more::seat(a, b));
        // rideable の席（ジョッキー・ラクダハスクは別）
        let seat = match (m.list.get(&v), m.list.get(&r)) {
            (Some(vm), Some(x)) if husk.is_none() && x.ai.jockey_seat.is_none() && vm.def().ride.as_ref().is_some_and(|d| !d.seats.is_empty()) => {
                let k = by_vehicle.get(&v).and_then(|l| l.iter().position(|&a| a == r)).unwrap_or(0);
                let i = vm.rider_count() + k;
                let n = vm.seated().max(i + 1);
                let d = vm.def().ride.as_ref().unwrap();
                let st = d.seat_for(i, n);
                let p = st.map_or([0.0; 3], |s| s.pos);
                let sc = vm.scale();
                let off = [p[0] * sc, p[1] * sc + rider_height(x), p[2] * sc];
                Some((off, st.and_then(|s| s.lock), st.and_then(|s| s.rotate_for(&x.def().families)), if i == 0 { 1u8 } else { 2 }))
            }
            _ => None,
        };
        let vinfo = m.list.get(&v).filter(|x| x.dead.is_none() && x.health > 0.0).map(|x| (x.pos, x.yaw, x.viewers.clone(), x.def().height, rotate(x, seat.map_or([0.0; 3], |s| s.0))));
        let x = m.list.get_mut(&r).unwrap();
        match vinfo {
            Some((p, yaw, vviewers, h, world)) if x.dead.is_none() => {
                let ty = if let Some((off, lock, rot, ty)) = seat {
                    x.pos = [p[0] + world[0], p[1] + world[1], p[2] + world[2]];
                    if x.ai.ride_seat != Some((off, lock, rot)) {
                        x.ai.ride_seat = Some((off, lock, rot));
                        x.meta_dirty = true;
                    }
                    ty
                } else {
                    // 席の高さ（ラヴェジャー 2.1。ほかは体の高さの 0.75）
                    let up = if h > 2.0 { 2.1 } else { h * 0.75 };
                    let (up, fwd) = husk.map(|s| (s.0[0], s.0[1])).unwrap_or((up, 0.0));
                    // ジョッキーの席（rideable の seats.position。jockey.rs）
                    let (up, fwd) = x.ai.jockey_seat.map(|s| (s[1], s[2])).unwrap_or((up, fwd));
                    let a = yaw.to_radians();
                    x.pos = [p[0] - a.sin() * fwd, p[1] + up, p[2] + a.cos() * fwd];
                    husk.map_or(1, |s| s.1)
                };
                x.vel = [0.0; 3];
                x.on_ground = true;
                x.ai.goal = None;
                x.ai.path.clear();
                if x.ai.look_at.is_none() {
                    x.yaw = yaw;
                }
                // 新しく見え始めた人へ（並びが変わったときの送り直しは上でまとめて）
                x.ai.ride_link = ty;
                let pkt = if seat.is_some() || spider.is_some() { pk::set_actor_link(v as i64, r as i64, ty, false, true) } else { pk::set_actor_link(v as i64, r as i64, ty, true, false) };
                let new: Vec<ConnId> = x.viewers.iter().copied().filter(|c| vviewers.contains(c) && !x.mount_sent.contains(c)).collect();
                for c in new {
                    out.push(c, pkt.clone());
                    x.mount_sent.insert(c);
                }
                x.mount_sent.retain(|c| x.viewers.contains(c));
            }
            _ => {
                // 乗り物が死んだ・消えた（BDS 1.26.70.3: immediate あり・rider_initiated あり）
                let rideable = seat.is_some();
                for &c in &x.mount_sent {
                    out.push(c, pk::set_actor_link(v as i64, r as i64, 0, true, rideable));
                }
                x.mount_sent.clear();
                x.mount = None;
                if spider.is_some() {
                    x.ai.jockey_seat = None;
                    x.meta_dirty = true;
                }
            }
        }
    }
}

/// 置く所（足元の中心）の近くに、防具立て・トロッコ・ボートがもうあるか（長押しで同じ所へ何個も置かない）
fn occupied(m: &super::Mobs, at: [f32; 3]) -> bool {
    m.list.values().any(|x| {
        x.dead.is_none()
            && matches!(x.def().id.as_str(), "minecraft:armor_stand" | "minecraft:minecart" | "minecraft:chest_minecart" | "minecraft:hopper_minecart" | "minecraft:tnt_minecart" | "minecraft:command_block_minecart" | "minecraft:boat" | "minecraft:chest_boat")
            && (x.pos[0] - at[0]).abs() < 0.5
            && (x.pos[2] - at[2]).abs() < 0.5
            && (x.pos[1] - at[1]).abs() < 1.0
    })
}

/// 乗っている間に手の物を使った（ClickAir）: 行動パックの boostable の物なら速くする・耐久を減らす（壊れたら replace_item）
pub fn boost(ents: &mut crate::game::entities::Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, out: &mut Outbox) {
    let Some(s) = sessions.get(&id) else { return };
    let Some((rid, _, _)) = s.body.riding else { return };
    let Some(held) = s.inv.held().cloned() else { return };
    let name = shared.tables.name(held.id).to_string();
    let creative = s.game_mode == 1;
    let slot = s.inv.held_slot as usize;
    let Some(x) = ents.mobs.list.get_mut(&rid) else { return };
    // バニラの豚・ストライダーは行動パックの boostable を持たないので、バニラの定義（bp/entities/pig.json・strider.json の saddled）から
    let vanilla = || -> Option<(f32, u32, Vec<(String, i32, Option<String>)>)> {
        let rod = Some("minecraft:fishing_rod".to_string());
        match x.def().id.as_str() {
            "minecraft:pig" if x.saddled => Some((VANILLA_BOOST, 60, vec![("minecraft:carrot_on_a_stick".into(), 2, rod)])),
            "minecraft:strider" if x.saddled => Some((VANILLA_BOOST, 320, vec![("minecraft:warped_fungus_on_a_stick".into(), 1, rod)])),
            _ => None,
        }
    };
    let custom = x.def().bpx.as_deref().and_then(|b| b.boost.clone());
    let is_custom = custom.is_some();
    let Some((mul, ticks, items)) = custom.or_else(vanilla) else { return };
    let Some((_, dmg, repl)) = items.iter().find(|i| i.0 == name) else { return };
    if is_custom {
        let st = x.bpx.get_or_insert_with(Default::default);
        if x.age < st.boost.0 {
            return;
        }
        st.boost = (x.age + ticks as u64, mul);
    } else {
        if x.age < x.item_boost.0 {
            return;
        }
        x.item_boost = (x.age + ticks as u64, mul);
        // BDS 1.26.70.3: 音 boost（体の高さ × 0.85）・速さの属性（0.25 → 0.7638）・走る印（flags 3）
        let at = x.eye();
        send_to(out, &x.viewers, &super::said(x, "boost", at));
        send_to(out, &x.viewers, &boost_attr(x, true));
        x.meta_dirty = true;
    }
    if creative {
        return;
    }
    let dur = shared.tables.info(held.id).map(|i| i.durability).unwrap_or(0);
    let next = if dur > 0 { crate::game::survival::damage_stack(held, *dmg, dur) } else { Some(held) };
    let next = next.or_else(|| repl.as_deref().and_then(|r| shared.tables.by_name(r)).map(|i| crate::game::items::Stack { id: i.id, meta: 0, count: 1, block_rid: 0, nbt: None, stack_id: 0 }));
    let s = sessions.get_mut(&id).unwrap();
    s.inv.set(crate::game::inventory::Inv::Main, slot, next);
    let sl = s.inv.main[slot].clone();
    out.push(id, crate::game::inventory::inventory_slot(0, slot as u32, &sl, &shared.tables));
}

/// BDS の LinksTag（乗り物の記録に乗り手の UniqueID）を読んだ乗り物へ、乗り手を乗せる。乗り手の記録は別のチャンクで
/// あとから読まれることがあるので、見つかるまで 400 tick 待つ（前は LinksTag を読まず、BDS から読んだ・KDS で保存した
/// 乗り物の乗り手が全部降りていた。12/14 資源1）。席・つながりは mob_riders が送る。
pub fn resolve_links(m: &mut Mobs) {
    let waiting: Vec<u64> = m.list.values().filter(|v| !v.link_wait.is_empty()).map(|v| v.rid).collect();
    for vid in waiting {
        let Some(v) = m.list.get_mut(&vid) else { continue };
        let mut wait = std::mem::take(&mut v.link_wait);
        let dim = v.dim;
        let mut keep = Vec::new();
        for (uid, t) in wait.drain(..) {
            let found = m.uid_rid.get(&uid).copied().filter(|&r| r != vid);
            match found.and_then(|r| m.list.get_mut(&r)) {
                Some(x) if x.dim == dim => {
                    if x.mount.is_none() {
                        x.mount = Some(vid);
                        if super::dbg() {
                            eprintln!("モブ: LinksTag で乗せた 乗り物 {vid} 乗り手 {} (保存の UniqueID {uid})", x.rid);
                        }
                    }
                }
                _ if t < 400 => keep.push((uid, t + 1)),
                _ => {}
            }
        }
        if let Some(v) = m.list.get_mut(&vid) {
            v.link_wait = keep;
        }
    }
}

#[cfg(test)]
mod equip_tests {
    use super::*;

    /// BDS 1.26.70.3 がロバ・馬で送った UpdateEquip の中身（NBT）とバイトまで同じ（12/23 に撮った）
    #[test]
    fn update_equip_like_bds() {
        let hex = |s: &str| (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect::<Vec<u8>>();
        let donkey = hex("0a000905736c6f74730a02090d61636365707465644974656d730a020a08736c6f744974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500000a046974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500030a736c6f744e756d626572000000");
        let horse = hex("0a000905736c6f74730a04090d61636365707465644974656d730a020a08736c6f744974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500000a046974656d0203417578ff7f08044e616d65106d696e6563726166743a736164646c6500030a736c6f744e756d6265720000090d61636365707465644974656d730a0c0a08736c6f744974656d0203417578ff7f08044e616d651b6d696e6563726166743a686f72736561726d6f726c65617468657200000a08736c6f744974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f7269726f6e00000a08736c6f744974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f72676f6c6400000a08736c6f744974656d0203417578ff7f08044e616d651b6d696e6563726166743a686f72736561726d6f726469616d6f6e6400000a08736c6f744974656d0203417578ff7f08044e616d651c6d696e6563726166743a636f707065725f686f7273655f61726d6f7200000a08736c6f744974656d0203417578ff7f08044e616d651f6d696e6563726166743a6e65746865726974655f686f7273655f61726d6f7200000a046974656d0203417578ff7f08044e616d65186d696e6563726166743a686f72736561726d6f7269726f6e00030a736c6f744e756d626572020000");
        assert!(update_equip(3, 7, "minecraft:donkey").ends_with(&donkey));
        assert!(update_equip(3, 7, "minecraft:camel").ends_with(&donkey));
        assert!(update_equip(3, 7, "minecraft:horse").ends_with(&horse));
        // 頭: 窓・種類 12・大きさ 0・番号（varint）
        let p = update_equip(3, 7, "minecraft:donkey");
        assert_eq!(p[p.len() - donkey.len() - 4..p.len() - donkey.len()], [3, 12, 0, 14]);
    }

    #[test]
    fn mount_slots_like_bds() {
        let ok = |id: &str, slot, n: &str| mount_accepts(&format!("minecraft:{id}"), slot, &format!("minecraft:{n}"));
        assert!(ok("horse", 0, "saddle") && ok("horse", 1, "iron_horse_armor") && ok("nautilus", 1, "iron_nautilus_armor"));
        assert!(!ok("horse", 0, "stone") && !ok("horse", 1, "stone") && !ok("horse", 1, "saddle") && !ok("horse", 1, "iron_nautilus_armor"));
        assert!(ok("donkey", 1, "stone") && !ok("donkey", 0, "stone"));
        assert!(ok("llama", 0, "red_carpet") && !ok("llama", 0, "saddle") && !ok("llama", 0, "moss_carpet") && ok("llama", 1, "stone"));
    }
}
