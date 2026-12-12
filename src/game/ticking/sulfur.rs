//! 濃い硫黄（minecraft:potent_sulfur。1.26.70）の蒸気（間欠泉）。
//!
//! 蒸気の粒はクライアントがブロックの状態（potent_sulfur_state = erupting / continuous）を見て出す。
//! サーバーは状態を変えるだけ（と音）。KDS は状態を変えていなかったので、置いたままの dry で蒸気が出なかった（12/12 資源4）。
//!
//! BDS 1.26.70.3 で撮ったこと（12/12。setblock で 下・硫黄・上 を縦に並べ、毎 tick 状態を読んだ）:
//! - 状態は置いた時と隣が変わった時に決まる: 上が水でない → dry・上が水で下が熱くない → wet・
//!   上が水で下がマグマ → dormant・上が水で下が溶岩 → continuous（焚き火・魂の焚き火は熱くない＝wet。流れる水でも同じ）。
//! - dormant は時々 erupting になり、しばらくして dormant へ戻る。長さはブロックごとに毎回同じ:
//!   水 1 段・上が空き 33 tick、上がふさがり 25、水 2 段 44、3 段 71。休みは 329〜758 tick（ブロックごとに違い、毎回同じ）。
//! - 音（LevelSoundEvent・実体の種類は空）: erupting になった時 geyser_eruption_start（ブロックの中心。水の柱の上が空いている時だけ）、
//!   40 tick 続いたら geyser_eruption_active（水の柱の上の面）。continuous は 40 tick ごとに geyser_continuous_eruption_active（同じ所）。
//! 休みの長さの決まり方（BDS の乱数）は分からないので、位置から作った数で 330〜760 tick にしている。

use super::kind::Liq;
use super::Tk;
use std::collections::HashMap;
use std::sync::Mutex;

const UP: [i32; 3] = [0, 1, 0];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Dry,
    Wet,
    Dormant,
    Erupting,
    Continuous,
}

impl St {
    fn name(self) -> &'static str {
        match self {
            St::Dry => "dry",
            St::Wet => "wet",
            St::Dormant => "dormant",
            St::Erupting => "erupting",
            St::Continuous => "continuous",
        }
    }
}

/// 位置ごとの予定（次元, 位置）→（今の段の始まり, 次に動く tick）。古い予約 tick を見分ける
static PLAN: Mutex<Option<HashMap<(i32, [i32; 3]), (u64, u64)>>> = Mutex::new(None);

fn plan_set(dim: i32, p: [i32; 3], start: u64, due: u64) {
    let mut g = PLAN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 100_000 {
        m.clear();
    }
    m.insert((dim, p), (start, due));
}
fn plan_get(dim: i32, p: [i32; 3]) -> Option<(u64, u64)> {
    PLAN.lock().unwrap().as_ref().and_then(|m| m.get(&(dim, p)).copied())
}
fn plan_clear(dim: i32, p: [i32; 3]) {
    if let Some(m) = PLAN.lock().unwrap().as_mut() {
        m.remove(&(dim, p));
    }
}

fn state_of(tk: &Tk, rid: u32) -> Option<St> {
    let b = tk.sh.blocks.by_hash(rid)?;
    if b.name != "minecraft:potent_sulfur" {
        return None;
    }
    let v = crate::game::blocks::state::get_s(&tk.sh.blocks, rid, "potent_sulfur_state")?;
    Some(match v {
        "wet" => St::Wet,
        "dormant" => St::Dormant,
        "erupting" => St::Erupting,
        "continuous" => St::Continuous,
        _ => St::Dry,
    })
}

fn rid_of(tk: &Tk, s: St) -> Option<u32> {
    tk.sh.blocks.states.iter().find(|b| b.name == "minecraft:potent_sulfur" && crate::game::blocks::state::get_s(&tk.sh.blocks, b.network_hash, "potent_sulfur_state") == Some(s.name())).map(|b| b.network_hash)
}

fn is_water(tk: &mut Tk, p: [i32; 3]) -> bool {
    let (a, b) = tk.layers(p);
    matches!(tk.k.liq(a), Some((Liq::Water, ..))) || matches!(tk.k.liq(b), Some((Liq::Water, ..)))
}

/// 上の水の段数（最大 16）と、その上が空いているか
fn column(tk: &mut Tk, p: [i32; 3]) -> (i32, bool) {
    let mut n = 0;
    let mut q = super::add(p, UP);
    while n < 16 && is_water(tk, q) {
        n += 1;
        q = super::add(q, UP);
    }
    let top = tk.get(q);
    (n, top == tk.k.air)
}

/// 置いた・隣が変わった時に決まる状態
fn wanted(tk: &mut Tk, p: [i32; 3]) -> St {
    if !is_water(tk, super::add(p, UP)) {
        return St::Dry;
    }
    let below = tk.get([p[0], p[1] - 1, p[2]]);
    if matches!(tk.k.liq(below), Some((Liq::Lava, ..))) {
        return St::Continuous;
    }
    let hot = tk.sh.blocks.by_hash(below).is_some_and(|b| b.name == "minecraft:magma");
    if hot { St::Dormant } else { St::Wet }
}

fn hash(p: [i32; 3]) -> u64 {
    let mut h = (p[0] as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (p[1] as i64 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ (p[2] as i64 as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 31;
    h.wrapping_mul(0x94D0_49BB_1331_11EB) >> 7
}

fn rest_ticks(p: [i32; 3]) -> u64 {
    330 + hash(p) % 431
}

fn erupt_ticks(depth: i32, open: bool) -> u64 {
    match depth {
        ..=1 => if open { 33 } else { 25 },
        2 => 44,
        _ => 71,
    }
}

fn sound(tk: &mut Tk, name: &str, at: [f32; 3]) {
    // BDS 1.26.70.3: 実体の種類は空
    let pk = crate::proto::packets::packet(123, |w| {
        w.string(name).vec3(at).vari32(-1).string("").bool(false).bool(false).i64(-1).bool(false);
    });
    tk.send_near([at[0].floor() as i32, at[1].floor() as i32, at[2].floor() as i32], pk);
}

fn top_at(p: [i32; 3], depth: i32) -> [f32; 3] {
    [p[0] as f32 + 0.5, (p[1] + 1 + depth) as f32, p[2] as f32 + 0.5]
}

fn set(tk: &mut Tk, p: [i32; 3], s: St) -> Option<u32> {
    let r = rid_of(tk, s)?;
    tk.set(p, r);
    Some(r)
}

fn arm(tk: &mut Tk, p: [i32; 3], rid: u32, delay: u64) {
    let dim = tk.w.dim;
    plan_set(dim, p, tk.now, tk.now + delay);
    tk.schedule(p, rid, delay);
}

/// 隣が変わった・置いた（mod.rs の neighbour から）
pub fn neighbour(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let Some(cur) = state_of(tk, rid) else { return };
    let want = wanted(tk, p);
    // 噴いている間は dormant のまま（終わりの予約で戻る）
    if want == cur || (cur == St::Erupting && want == St::Dormant) {
        if plan_get(tk.w.dim, p).is_none() {
            start(tk, p, cur, rid);
        }
        return;
    }
    let Some(r) = set(tk, p, want) else { return };
    start(tk, p, want, r);
}

/// その状態の予約を入れる（dormant → 休みのあと噴く・continuous → 40 tick ごとの音）
fn start(tk: &mut Tk, p: [i32; 3], s: St, rid: u32) {
    match s {
        St::Dormant => arm(tk, p, rid, rest_ticks(p)),
        St::Continuous => arm(tk, p, rid, 40),
        St::Erupting => {
            // 予定を失った噴き（読み込み直しなど）: すぐ終わらせる
            arm(tk, p, rid, 1)
        }
        _ => plan_clear(tk.w.dim, p),
    }
}

/// ランダム tick: 生成された・前から置いてあった硫黄にも状態と予約を入れる
pub fn random(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let due = plan_get(tk.w.dim, p).map(|x| x.1);
    if due.is_none_or(|d| d + 20 < tk.now) {
        plan_clear(tk.w.dim, p);
        neighbour(tk, p, rid);
    }
}

/// 予約 tick
pub fn scheduled(tk: &mut Tk, p: [i32; 3], rid: u32) {
    let dim = tk.w.dim;
    let Some((since, due)) = plan_get(dim, p) else { return };
    if due != tk.now {
        return; // 古い予約
    }
    let Some(cur) = state_of(tk, rid) else { return };
    match cur {
        St::Dormant => {
            if wanted(tk, p) != St::Dormant {
                return neighbour(tk, p, rid);
            }
            let Some(r) = set(tk, p, St::Erupting) else { return };
            let (depth, open) = column(tk, p);
            if open {
                sound(tk, "geyser_eruption_start", [p[0] as f32 + 0.5, p[1] as f32 + 0.5, p[2] as f32 + 0.5]);
            }
            let len = erupt_ticks(depth, open);
            let first = if len > 40 { 40 } else { len };
            plan_set(dim, p, tk.now, tk.now + first);
            tk.schedule(p, r, first);
        }
        St::Erupting => {
            let (depth, open) = column(tk, p);
            let len = erupt_ticks(depth, open);
            let gone = tk.now - since;
            if gone == 40 && len > 40 {
                sound(tk, "geyser_eruption_active", top_at(p, depth));
                plan_set(dim, p, since, since + len);
                tk.schedule(p, rid, len - 40);
                return;
            }
            let want = wanted(tk, p);
            let Some(r) = set(tk, p, want) else { return };
            start(tk, p, want, r);
        }
        St::Continuous => {
            if wanted(tk, p) != St::Continuous {
                return neighbour(tk, p, rid);
            }
            let (depth, _) = column(tk, p);
            sound(tk, "geyser_continuous_eruption_active", top_at(p, depth));
            arm(tk, p, rid, 40);
        }
        _ => plan_clear(dim, p),
    }
}
