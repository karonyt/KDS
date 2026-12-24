//! ブロックの検査: 届かない距離の破壊・設置・触る、壊す時間が短すぎる（server-authoritative-block-breaking）、
//! クリエイティブでない人の「クリエイティブで壊す」、空気への設置、見えない所（壁の向こう・裏の面）への設置。

use super::{cfg, dist_to_aabb, flag, line_blocked};
use crate::game::session::{Session, Shared};

#[derive(Default)]
pub struct BreakState {
    /// 壊している位置・進み（1.0 で壊れる）・始めた tick
    pub pos: Option<[i32; 3]>,
    pub progress: f32,
    pub started: u64,
    /// 数えた入力の数（クライアントの 1 tick = 1 つ。サーバーの tick より速く送って進めるのは数えない）
    pub inputs: u64,
    /// 始めた時刻（サーバーが重くて tick が遅れても、経った時間ぶんの入力は数える）
    pub at: Option<std::time::Instant>,
    /// 叩き始め（0）で始めた。長押しで次へ移った（27）ときは偽で、サーバーが時間で壊すのは 1 入力遅い（early）
    pub fresh: bool,
    /// 叩き始めたときに要ると見た時間（need_ticks）と、途中でそれが変わったか（持ち替え・跳んだ・着地した・水・採掘速度の効果）
    pub base: f32,
    pub changed: bool,
    /// サーバーが時間で壊した（壊そうとした）位置と tick。クライアントの「壊したと予測」（26）は 2 tick ほど遅れて届く。
    /// スクリプトや国の権限で止められてブロックが残ると、その遅れた 26 が「叩いていない」速すぎる破壊に見えるので、ここで見分ける
    pub done: Vec<([i32; 3], u64)>,
}

/// 壊す検査のログ（KARO_BREAKLOG=1 のとき。12/15 玄武岩のゴーストブロック: どこで・何 tick 目に断ったかを残す）
pub fn blog(s: &Session, what: &str, pos: [i32; 3], extra: std::fmt::Arguments) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("KARO_BREAKLOG").is_some()) {
        use std::io::Write;
        // 標準エラーはサーバーのログに出ないことがあるので、KARO_BREAKLOG の値をファイル名として書き足す
        let path = std::env::var("KARO_BREAKLOG").unwrap_or_default();
        let path = if path.len() > 1 { path } else { "/tmp/karo-breaklog.txt".to_string() };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "壊す検査: tick={} {what} {:?} 追跡={:?} 進み={:.2} 入力={} {extra}", s.tick, pos, s.ac.bk.pos, s.ac.bk.progress, s.ac.bk.inputs);
        }
    }
}

/// 届く距離（目からブロックのいちばん近い点まで）。BDS の pick range（サバイバル 5・クリエイティブ 12）× scalar
pub fn reach(s: &Session) -> f32 {
    let base = if s.game_mode == 1 { 12.0 } else { 5.0 };
    base * cfg().pick_range_scalar
}

pub(super) fn block_dist(s: &Session, p: [i32; 3]) -> f32 {
    block_dist_from(s.position, p)
}

fn block_dist_from(eye: [f32; 3], p: [i32; 3]) -> f32 {
    let min = [p[0] as f32, p[1] as f32, p[2] as f32];
    dist_to_aabb(eye, min, [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0])
}

/// 壊すのにかかる tick（道具・効率・採掘速度上昇/低下・水中・空中。バニラと同じ ×5）
pub fn need_ticks(s: &Session, shared: &Shared, block: u32) -> f32 {
    let mut t = crate::game::players::break_ticks(s, shared, block);
    if t <= 0.0 {
        return 0.0;
    }
    // 頭が水の中で、水中採掘が無い
    // 泳いでいるときは目が低い（足元 +0.4。survival.rs の look_around と同じ）
    let ey = if s.body.swimming { s.position[1] - 1.62 + 0.4 } else { s.position[1] };
    let eye = [s.position[0].floor() as i32, ey.floor() as i32, s.position[2].floor() as i32];
    let in_water = shared
        .world()
        .and_then(|w| w.block_at(eye, &shared.blocks, shared.air, shared.fallback_block))
        .and_then(|r| shared.blocks.by_hash(r))
        .is_some_and(|b| b.name.ends_with("water"));
    let aqua = s.inv.armor.first().and_then(|a| a.as_ref()).is_some_and(|h| crate::game::enchant::level(h, 8) > 0);
    if in_water && !aqua {
        t *= 5.0;
    }
    // 空中は ×5。地面かは、動きの検査の見立てか、クライアントの「縦にぶつかっている」（VerticalCollision）のどちらか。
    // 動きの検査はサーバーが当たり判定を知らない物（独自ブロック・乗れるエンティティなど）の上や、テレポートを受け取る前は
    // 「空中」と見ることがあり、そのときクライアントは 1 倍で掘り終わるのに、ここでは 5 倍要るとして断っていた（推測。12/13）
    let client_ground = s.input_flags & (1u128 << crate::proto::packets::input::VERTICAL_COLLISION) != 0;
    if !super::movement::on_ground(s) && !client_ground && s.body.riding.is_none() {
        t *= 5.0;
    }
    t
}

/// 壊し始めた（叩いた・長押しで次へ）
pub fn start(s: &mut Session, pos: [i32; 3], fresh: bool) {
    // サーバーが時間で壊した所を、あとの tick にもう一度叩き始めた（置き直した葉などを効率つきのハサミで即壊し）。
    // その「壊したと予測」（26）は遅れて届いたものではないので、late_predict で捨てない。
    // 前は同じ所を 10 tick 以内に壊し直すと 26 を捨て、サーバーの時間の破壊も 26 で取り消して、ブロックが残っていた（12/14）
    let tick = s.tick;
    s.ac.bk.done.retain(|&(p, t)| !(p == pos && tick > t) && tick <= t + 10);
    if s.ac.bk.pos != Some(pos) {
        s.ac.bk = BreakState { pos: Some(pos), progress: 0.0, started: s.tick, inputs: 0, at: Some(std::time::Instant::now()), fresh, base: 0.0, changed: false, done: std::mem::take(&mut s.ac.bk.done) };
    }
}

/// サーバーが時間で壊したあと、同じ所への遅れた「壊したと予測」（26）か（10 tick まで）
pub fn late_predict(s: &Session, pos: [i32; 3]) -> bool {
    s.ac.bk.done.iter().any(|&(p, t)| p == pos && s.tick <= t + 10)
}

/// 別の所を壊している最中は、前の所の 26・送り直しで追跡を止めない
pub fn stop_at(s: &mut Session, pos: [i32; 3]) {
    if s.ac.bk.pos == Some(pos) {
        stop(s);
    }
}

pub fn stop(s: &mut Session) {
    s.ac.bk.pos = None;
    s.ac.bk.progress = 0.0;
}

/// PlayerAuthInput のたびに進める（その tick の水中・空中で）。
/// 入力はクライアントの tick ごとに 1 つ。届くのがまとまっても数えるが、サーバーの経った tick + 4 を超えた分
/// （入力を速く送って早く壊す）は数えない。
pub fn advance(s: &mut Session, shared: &Shared) {
    let Some(p) = s.ac.bk.pos else { return };
    // 上限は「サーバーの経った tick」と「経った時間 ÷ 50ms」の多いほう + 4。サーバーが重く 1 秒に 20 tick 回らないと、
    // クライアントは時間どおりに壊し終わるのに進みが足りず「速すぎる破壊」で断っていた（12/13 Earth「ブロックが壊せない」の候補）
    let real = s.ac.bk.at.map_or(0, |t| (t.elapsed().as_millis() / 50) as u64);
    if s.ac.bk.inputs > s.tick.saturating_sub(s.ac.bk.started).max(real) + 4 {
        return;
    }
    s.ac.bk.inputs += 1;
    let Some(w) = shared.world() else { return };
    let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    if b == shared.air {
        stop(s);
        return;
    }
    let need = need_ticks(s, shared, b);
    if s.ac.bk.base > 0.0 && (need - s.ac.bk.base).abs() > 1e-3 {
        s.ac.bk.changed = true;
    }
    s.ac.bk.progress += if need <= 0.0 { 1.0 } else { 1.0 / need };
}

/// 統合版でサーバーが時間で壊す tick。叩き始めの入力を 0 として、切り上げた必要な時間から何入力早く壊すか。
/// BDS 1.26.70.3 で測った（12/23）: 叩き始め（0）は 1 入力早く（ネザライト＋効率 V の石 1.3 → 1・石炭 2.6 → 2、ダイヤの石 5.6 → 5、
/// 素手の土 15 → 14）、長押しで次のブロックへ移った分（27）はそれより 1 入力遅い（2・3・6・15）。
/// 前はどちらも 2 早く、クライアントが自分で掘り終わる前にブロックが消えていた。クライアントは自分で掘り終えたときだけ間
/// （6 tick。https://minecraft.wiki/w/Breaking ）を置くので、間が無くなって続けて掘る速さが急に上がる（#1545。本番の記録でも、
/// 同じ人の石が BDS の頃は 1 秒 2〜3 個、KDS では 4〜8 個になる秒が混ざっていた）
pub fn early(fresh: bool) -> u64 {
    fresh as u64
}

/// 叩き始めてからの時間だけで見て、サーバーが壊す頃か（need は切り上げた tick）
pub fn time_up(tick: u64, start: u64, need: u64, early: u64) -> bool {
    tick + early >= start + need
}

/// サーバーが壊す頃か。途中で掘る速さが変わったら（持ち替え・跳んだ・着地した・水・採掘速度の効果）、始めに決めた時間は
/// 当てはまらないので、入力ごとの進みだけで見る。BDS 1.26.70.3 で測った（12/24）: 手で 4 入力叩いてダイヤのツルハシに持ち替えた石は
/// 9 入力目で壊れ、ツルハシで 5 入力叩いて手に持ち替えた石炭鉱石は壊れない。ダイヤのツルハシの石は、ずっと浮いていると 28（地上の 5 倍。
/// https://minecraft.wiki/w/Breaking ）、跳んですぐ叩き始めて着地すると 15、ゆっくり落ちながらだと 20 入力目（地上は 5）。
/// 前は始めの時間のまま壊し、地上で叩き始めて跳ぶとクライアントより早く、跳んで叩き始めると着地しても遅かった
pub fn due(changed: bool, by_time: bool, by_progress: bool, count: bool) -> bool {
    if changed { by_progress } else { by_time || count && by_progress }
}

/// サーバーの数えで壊れる頃か（early tick だけ早く終わったと見る。統合版は early()）
pub fn server_done(s: &Session, shared: &Shared, early: f32) -> bool {
    let Some(p) = s.ac.bk.pos else { return false };
    let Some(w) = shared.world() else { return false };
    let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let need = need_ticks(s, shared, b).max(1.0);
    progress_done(s.ac.bk.progress, need, early)
}

/// 進み（叩き始めの次の入力から 1 / need ずつ）で見て、壊す頃か。1/need を足していく丸めの分だけゆるめる
fn progress_done(progress: f32, need: f32, early: f32) -> bool {
    progress + early / need >= 1.0 - 1e-4
}

/// 壊したと言ってきた（26 = 壊したと予測・13 = クリエイティブで壊す・UseItem 2）。受け入れるか。
pub fn may_break(s: &mut Session, shared: &Shared, pos: [i32; 3], action: i32) -> bool {
    let c = cfg();
    if !c.block.on() {
        return true;
    }
    let enforce = c.block.enforce();
    if action == 13 && s.game_mode != 1 {
        let gm = s.game_mode;
        flag(s, "クリエイティブの破壊", format_args!("ゲームモード {gm} で {:?}", pos));
        return !enforce;
    }
    let d = block_dist(s, pos);
    // 壊したと言ってきた（26）ときは余裕を持たせる。掘りながら速く動くと、サーバーの見る位置が遅れて届かないことになり、
    // クライアントだけ壊れた表示になる（ゴーストブロック。12/16 運営「速すぎるから」）
    let slack = if action == 26 { 1.5 } else { 0.0 };
    if d > reach(s) + slack {
        blog(s, "断る:届かない", pos, format_args!("{d:.1}"));
        flag(s, "届かない破壊", format_args!("{d:.1} ブロック（上限 {:.1}）{:?}", reach(s), pos));
        return !enforce;
    }
    // 壊す速さ・間隔・同じ tick の複数個を理由にした拒否はしない（12/15 運営の方針）。
    // BDS 1.26.70.3 は壊す時間をほとんど見ず（12/14 実測: 黒曜石を数入力で壊せる・採掘速度上昇 255 でも 1 入力で壊せる）、
    // KDS が断ると、クライアントでは消えたのにサーバーに残る「ゴーストブロック」になった（効率 V＋採掘速度上昇で毎 tick 壊す玄武岩製造機）。
    // 断るのは BDS も断る「届かない距離」と「クリエイティブでないのにクリエイティブの破壊」だけ。
    let _ = (shared, c.break_time);
    true
}

/// ブロックに使う（置く・触る）。受け入れるか。
pub fn may_use_on(s: &mut Session, shared: &Shared, pos: [i32; 3], face: u8, click: [f32; 3]) -> bool {
    let c = cfg();
    if !c.block.on() || s.game_mode == 6 {
        return true;
    }
    let enforce = c.block.enforce();
    // 目の位置。体が横になっている（泳ぐ・這う・滑空・頭がつかえて這わされる）ときの本当の目は足もと +0.4 で、
    // 届く位置（足もと +1.62）とは違う。どちらかの目から見えればよい（前より厳しくはしない）。
    // 12/19 #1588: 高さ 1 のすきまで這っていると、+1.62 の目は天井の中にあり、前の床や行き止まりの壁へ置くと
    // 線が天井を通って「壁越しの設置」で断っていた。BDS 1.26.70.3 は同じ操作で置けた（tools: ticket-ops/incident-1588/swimdrop）。
    // 目の高さの出典: https://minecraft.wiki/w/Player （eye height 0.4 m when swimming, crawling, or gliding）
    let low = crate::game::survival::low_pose(s, shared);
    let eyes: Vec<[f32; 3]> = if low { vec![s.position, [s.position[0], s.position[1] - 1.62 + 0.4, s.position[2]]] } else { vec![s.position] };
    let d = eyes.iter().map(|&e| block_dist_from(e, pos)).fold(f32::MAX, f32::min);
    if d > reach(s) {
        flag(s, "届かない設置", format_args!("{d:.1} ブロック（上限 {:.1}）{:?}", reach(s), pos));
        return !enforce;
    }
    let Some(w) = shared.world() else { return true };
    let rid = w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let name = shared.blocks.by_hash(rid).map(|b| b.name.as_str()).unwrap_or("");
    // この tick にまだ置いていない設置（同じまとめで続けて来た）の先なら空気でもよい（12/12 資源4: ジャンプブリッジで、
    // 直前に置いたブロックの横へ置くと「空気への設置」で断っていた。置く処理は tick の後半なので、そのときはまだ空気）
    let pending = s.events.iter().any(|e| matches!(e, crate::game::session::Event::Block(crate::game::blocks::BlockEv::UseOn { pos: p, face: f, .. }) if crate::game::blocks::place::side(*p, *f) == pos));
    if !pending && (rid == shared.air || name == "minecraft:air" || name.ends_with("cave_air") || name.ends_with("void_air")) && !w.recently_changed(pos, 4096) {
        flag(s, "空気への設置", format_args!("{:?} 面 {face}", pos));
        return !enforce;
    }
    // 足場に足場を使う: 上の面なら柱のてっぺんに積む（blocks/place.rs）。てっぺんは頭より高く離れていることがあるので、
    // 面の向き・壁越しは見ない（12/14 Earth: 頭より高い柱の足場に足場を使っても積み上がらなかった）
    if name == "minecraft:scaffolding" && s.inv.held().is_some_and(|h| shared.tables.name(h.id) == "minecraft:scaffolding") {
        return true;
    }
    // 見えない面（裏の面）: 目が面の外側にいるか（1 ブロックの余裕）
    let (axis, sign, plane) = match face {
        0 => (1, -1.0, pos[1] as f32),
        1 => (1, 1.0, pos[1] as f32 + 1.0),
        2 => (2, -1.0, pos[2] as f32),
        3 => (2, 1.0, pos[2] as f32 + 1.0),
        4 => (0, -1.0, pos[0] as f32),
        _ => (0, 1.0, pos[0] as f32 + 1.0),
    };
    // 横の面（axis が縦でない）は、目が面の内側にいても受ける。ジャンプブリッジ・長押しの連続置き・置き補助（タッチ/コントローラー）は、
    // 足元や前の空中のブロックの「向こう側の面」へ送ってくる（12/14 本番「ブロックが置いて見えて消える」。壁越しは下の line_blocked が見る）。
    // 上下の面は今までどおり（目から 1 ブロックの余裕）
    let margin = if axis == 1 { 1.0 } else { reach(s) + 1.0 };
    if eyes.iter().all(|e| (e[axis] - plane) * sign < -margin) {
        let eye = s.position;
        flag(s, "見えない面への設置", format_args!("{:?} 面 {face}・目 {:?}", pos, eye.map(|v| (v * 10.0).round() / 10.0)));
        return !enforce;
    }
    // 壁越し: 目から当てた点までの線が、丸ごとの不透明なブロックの中を通る
    let ok_click = click.iter().all(|v| (-0.01..=1.01).contains(v));
    let mut at = if ok_click { [pos[0] as f32 + click[0], pos[1] as f32 + click[1], pos[2] as f32 + click[2]] } else { [pos[0] as f32 + 0.5, pos[1] as f32 + 0.5, pos[2] as f32 + 0.5] };
    at[axis] = plane;
    let side = crate::game::blocks::place::side(pos, face);
    let mut blocked = None;
    for &eye in &eyes {
        let eye_b = [eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32];
        match line_blocked(shared, eye, at, 0.15, &[pos, side, eye_b]) {
            None => {
                blocked = None;
                break;
            }
            Some(b) => blocked = blocked.or(Some(b)),
        }
    }
    if let Some(b) = blocked {
        flag(s, "壁越しの設置", format_args!("{:?} 面 {face}（間に {:?}）", pos, b));
        return !enforce;
    }
    true
}

#[cfg(test)]
mod dig_time_tests {
    use super::*;

    /// 始めの入力を 0 として、サーバーが壊す入力の番号（時間の数え・進みの数え）
    fn broken_at(need: f32, fresh: bool) -> (u64, u64) {
        let e = early(fresh);
        let by_time = (0..).find(|&k| time_up(100 + k, 100, need.ceil() as u64, e)).unwrap();
        let mut progress = 0.0f32;
        let mut k = 0;
        while !progress_done(progress, need, e as f32) {
            progress += 1.0 / need;
            k += 1;
        }
        (by_time, k)
    }

    /// BDS 1.26.70.3 で測った番号（硬さ × 1.5 × 20 ÷ 速さ）。叩き始め（0）・長押しで次へ（27）
    #[test]
    fn server_breaks_when_bds_does() {
        for (what, need, want) in [
            ("ネザライト 効率 V の石", 45.0 / 35.0, 1),
            ("ネザライト 効率 V の石炭鉱石", 90.0 / 35.0, 2),
            ("ダイヤの石", 45.0 / 8.0, 5),
            ("ダイヤの石炭鉱石", 90.0 / 8.0, 11),
            ("素手の土", 15.0, 14),
        ] {
            assert_eq!(broken_at(need, true), (want, want), "{what}");
            assert_eq!(broken_at(need, false), (want + 1, want + 1), "{what} 長押しで次へ");
        }
        assert_eq!(broken_at(1.0, true), (0, 0), "すぐ壊れる物");
    }

    /// 途中で掘る速さが変わったとき（need = 入力ごとの必要な時間。始めの入力を 0 とする）。BDS 1.26.70.3 で測った番号
    #[test]
    fn change_of_speed_counts_by_progress() {
        let broken = |need: &dyn Fn(u64) -> f32| {
            let (start, mut progress, mut changed) = (need(0), 0.0f32, false);
            (1..=36u64).find(|&k| {
                changed |= need(k) != start;
                progress += 1.0 / need(k);
                due(changed, time_up(k, 0, start.ceil() as u64, early(true)), progress_done(progress, need(k), early(true) as f32), false)
            })
        };
        assert_eq!(broken(&|k| if k <= 4 { 150.0 } else { 45.0 / 8.0 }), Some(9), "手 → ダイヤのツルハシで石");
        assert_eq!(broken(&|k| if k <= 5 { 90.0 / 8.0 } else { 300.0 }), None, "ダイヤのツルハシ → 手で石炭鉱石");
        assert_eq!(broken(&|_| 90.0 / 8.0), Some(11), "持ち替えない");
        let (land, air) = (45.0 / 8.0, 45.0 / 8.0 * 5.0);
        assert_eq!(broken(&|_| air), Some(28), "ずっと浮いている");
        assert_eq!(broken(&|k| if k <= 12 { air } else { land }), Some(15), "跳んで叩き始めて着地");
        assert_eq!(broken(&|k| if k <= 18 { air } else { land }), Some(20), "ゆっくり落ちて着地");
        assert_eq!(broken(&|k| if k == 0 || k > 12 { land } else { air }), Some(15), "地上で叩き始めて跳ぶ");
    }
}
