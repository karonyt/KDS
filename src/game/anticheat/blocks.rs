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
    /// サーバーが時間で壊した（壊そうとした）位置と tick。クライアントの「壊したと予測」（26）は 2 tick ほど遅れて届く。
    /// スクリプトや国の権限で止められてブロックが残ると、その遅れた 26 が「叩いていない」速すぎる破壊に見えるので、ここで見分ける
    pub done: Option<([i32; 3], u64)>,
}

/// 届く距離（目からブロックのいちばん近い点まで）。BDS の pick range（サバイバル 5・クリエイティブ 12）× scalar
pub fn reach(s: &Session) -> f32 {
    let base = if s.game_mode == 1 { 12.0 } else { 5.0 };
    base * cfg().pick_range_scalar
}

fn block_dist(s: &Session, p: [i32; 3]) -> f32 {
    let min = [p[0] as f32, p[1] as f32, p[2] as f32];
    dist_to_aabb(s.position, min, [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0])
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
pub fn start(s: &mut Session, pos: [i32; 3]) {
    // サーバーが時間で壊した所を、あとの tick にもう一度叩き始めた（置き直した葉などを効率つきのハサミで即壊し）。
    // その「壊したと予測」（26）は遅れて届いたものではないので、late_predict で捨てない。
    // 前は同じ所を 10 tick 以内に壊し直すと 26 を捨て、サーバーの時間の破壊も 26 で取り消して、ブロックが残っていた（12/14）
    if s.ac.bk.done.is_some_and(|(p, t)| p == pos && s.tick > t) {
        s.ac.bk.done = None;
    }
    if s.ac.bk.pos != Some(pos) {
        s.ac.bk = BreakState { pos: Some(pos), progress: 0.0, started: s.tick, inputs: 0, at: Some(std::time::Instant::now()), done: s.ac.bk.done };
    }
}

/// サーバーが時間で壊したあと、同じ所への遅れた「壊したと予測」（26）か（10 tick まで）
pub fn late_predict(s: &Session, pos: [i32; 3]) -> bool {
    s.ac.bk.done.is_some_and(|(p, t)| p == pos && s.tick <= t + 10)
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
    s.ac.bk.progress += if need <= 0.0 { 1.0 } else { 1.0 / need };
}

/// サーバーの数えで壊れる頃か（2 tick の遅れは許す）
pub fn server_done(s: &Session, shared: &Shared) -> bool {
    let Some(p) = s.ac.bk.pos else { return false };
    let Some(w) = shared.world() else { return false };
    let b = w.block_at(p, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    let need = need_ticks(s, shared, b).max(1.0);
    s.ac.bk.progress + 2.0 / need >= 1.0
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
    if d > reach(s) {
        flag(s, "届かない破壊", format_args!("{d:.1} ブロック（上限 {:.1}）{:?}", reach(s), pos));
        return !enforce;
    }
    if s.game_mode != 0 || !c.break_time {
        return true;
    }
    let Some(w) = shared.world() else { return true };
    let b = w.block_at(pos, &shared.blocks, shared.air, shared.fallback_block).unwrap_or(shared.air);
    if b == shared.air {
        return true;
    }
    let need = need_ticks(s, shared, b);
    // すぐ壊れる物（硬さ 0・急ぎで 1 tick）
    if need <= 1.0 {
        return true;
    }
    let (have, same) = (s.ac.bk.progress, s.ac.bk.pos == Some(pos));
    let lim = if c.strict { 0.85 } else { 0.7 };
    // server_done と同じ 2 tick の遅れも許す。前は server_done が「壊れる頃」と見てサーバー自身が壊しに来たのに、
    // ここで進み 0.7 未満を「速すぎる」と断っていた（壊す時間が 1〜3 tick ほどの速い掘り＝ダイヤ＋効率・採掘速度上昇などで、
    // 石が壊れないままになる。12/13 試験鯖: ダイヤのツルハシ効率 V で石を 2 tick → 断られた）
    if same && (have >= lim || have + 2.0 / need >= 1.0) {
        return true;
    }
    // BDS 1.26.70.3 は壊す時間をほとんど見ない（12/14 実測: ネザライトのツルハシ効率 V で黒曜石＝本当は 43 tick を、
    // 叩き始めて 3 入力ほど続ければ壊せる。採掘速度上昇があれば 2。KDS は 0.7 未満＝30 tick 未満を断っていた）。
    // 効率・採掘速度上昇・水中・空中の数え方が 1 つでも本物のクライアントとずれると、クライアントは壊れて見えるのにサーバーは断る
    // 「見た目だけ壊れる」になる（12/14 玄武岩製造機）。厳しい設定（strict）でなければ、同じ所を 3 入力以上叩いていれば通す。
    if same && !c.strict && s.ac.bk.inputs >= 3 {
        return true;
    }
    let name = shared.blocks.by_hash(b).map(|b| b.name.clone()).unwrap_or_default();
    flag(
        s,
        "速すぎる破壊",
        format_args!("{name} {:?} 進み {:.0}%（要る {need:.0} tick・{}）", pos, if same { have * 100.0 } else { 0.0 }, if same { "同じ所" } else { "叩いていない" }),
    );
    !enforce
}

/// ブロックに使う（置く・触る）。受け入れるか。
pub fn may_use_on(s: &mut Session, shared: &Shared, pos: [i32; 3], face: u8, click: [f32; 3]) -> bool {
    let c = cfg();
    if !c.block.on() || s.game_mode == 6 {
        return true;
    }
    let enforce = c.block.enforce();
    let d = block_dist(s, pos);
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
    let eye = s.position;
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
    if (eye[axis] - plane) * sign < -margin {
        flag(s, "見えない面への設置", format_args!("{:?} 面 {face}・目 {:?}", pos, eye.map(|v| (v * 10.0).round() / 10.0)));
        return !enforce;
    }
    // 壁越し: 目から当てた点までの線が、丸ごとの不透明なブロックの中を通る
    let ok_click = click.iter().all(|v| (-0.01..=1.01).contains(v));
    let mut at = if ok_click { [pos[0] as f32 + click[0], pos[1] as f32 + click[1], pos[2] as f32 + click[2]] } else { [pos[0] as f32 + 0.5, pos[1] as f32 + 0.5, pos[2] as f32 + 0.5] };
    at[axis] = plane;
    let side = crate::game::blocks::place::side(pos, face);
    let eye_b = [eye[0].floor() as i32, eye[1].floor() as i32, eye[2].floor() as i32];
    if let Some(b) = line_blocked(shared, eye, at, 0.15, &[pos, side, eye_b]) {
        flag(s, "壁越しの設置", format_args!("{:?} 面 {face}（間に {:?}）", pos, b));
        return !enforce;
    }
    true
}
