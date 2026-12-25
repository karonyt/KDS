//! ピストン・粘着ピストン（統合版。12/6 BDS 1.26.66 の UpdateBlock と BlockActorData の順に合わせた）。
//!
//! 伸びる: eval で PistonArm を State 1（AttachedBlocks に動かすブロック）→ 1 tick 後に動かす先を moving_block
//! （MovingBlock の中に元のブロック）、元の所を空気、頭を piston_arm_collision → 2 tick 後に音 piston.out と State 2
//! → 3 tick 後に moving_block を元のブロックへ。縮む: State 3 → 頭を消す（粘着は引くブロックを moving_block）→ 音 piston.in と State 0 → 落ち着く。
//! 押せるのは 12 個まで。押せないもの（黒曜石・岩盤・伸びたピストン・ベッド・エンチャント台など）は押さない。
//! ブロックエンティティのあるもの（チェスト・ホッパー・かまど・樽など）は中身ごと動かす（BDS と同じ。moving_block の movingEntity に入れて運ぶ）。
//! 伸び始め（State 1）で Fx::Unload を出し、開いている画面を閉じて中身をワールドへ書かせてから、次の tick に読む。
//! 押すと壊れるもの（草・たいまつ・レッドストーンの部品など）は壊してドロップ。スライムとハチミツは隣をくっつけて動かす。

use super::super::kind::{opp, piston_state, side, Table, BREAKS, HAS_BE, HONEY, IMMOVABLE, K, LIQUID, MEASURABLE, NO_PULL, P, SLIME};
use super::{Engine, Fx, Move, Task, World, PUSH_LIMIT};
use crate::game::blocks::state::{self, V};
use crate::proto::nbt::{Compound, Value};

fn pos_list(ps: &[P]) -> Value {
    Value::List(3, ps.iter().flat_map(|p| p.iter().map(|&v| Value::Int(v))).collect())
}

fn arm_be(p: P, state_v: i8, progress: f32, last: f32, sticky: bool, attached: &[P], breaks: &[P]) -> Compound {
    let mut c = Compound::new();
    c.insert("AttachedBlocks", pos_list(attached));
    c.insert("BlockEntityVersion", Value::Int(0));
    c.insert("BreakBlocks", pos_list(breaks));
    c.insert("LastProgress", Value::Float(last));
    c.insert("NewState", Value::Byte(state_v));
    c.insert("Progress", Value::Float(progress));
    c.insert("State", Value::Byte(state_v));
    c.insert("Sticky", Value::Byte(sticky as i8));
    c.insert("id", Value::String("PistonArm".into()));
    c.insert("isMovable", Value::Byte((state_v == 0) as i8));
    c.insert("x", Value::Int(p[0]));
    c.insert("y", Value::Int(p[1]));
    c.insert("z", Value::Int(p[2]));
    c
}

fn block_compound(w: &dyn World, rid: u32) -> Compound {
    let mut c = Compound::new();
    match w.blocks().by_hash(rid) {
        Some(b) => {
            c.insert("name", Value::String(b.name.clone()));
            c.insert("states", Value::Compound(b.states.clone()));
            c.insert("version", Value::Int(b.version));
        }
        None => {
            c.insert("name", Value::String("minecraft:air".into()));
            c.insert("states", Value::Compound(Compound::new()));
            c.insert("version", Value::Int(18168865));
        }
    }
    c
}

impl Engine {
    fn movable(&mut self, t: &Table, w: &mut dyn World, q: P, piston: P) -> Mov {
        if !crate::world::terrain_gen::y_in(q[1]) || q == piston {
            return Mov::No;
        }
        // ほかのピストンがこの tick に動かすと決めた（段 0 の）ブロック・行き先・頭の所は、次の tick に moving_block になる。
        // 押すものにも、押し込む先にも使わない（前は 2 つのピストンが同じブロックを同じ tick に押すと、両方の行き先に
        // 同じブロックができて増えた・同じ所へ押し込むと片方が消えた。BDS 1.26.70.3 では片方だけが動き、もう片方は伸びない。
        // #1521 Earth のクレーンゲームで棚が増えた・彩釉テラコッタが 1 つ減った）
        if self.claimed(q, piston) {
            return Mov::No;
        }
        let r = w.get(q);
        if r == t.air {
            return Mov::Air;
        }
        // 縮むピストン自身の頭の所は空くものとして扱う
        if matches!(t.kind(r), K::PistonHead { .. }) && (0..6u8).any(|f| side(q, f) == piston) {
            return Mov::Air;
        }
        let f = t.flags(r);
        if f & (LIQUID | BREAKS) != 0 {
            return Mov::Break;
        }
        // 縮んだピストンは押せる（表の固さでは押せない扱いになるので先に見る）。
        // ブロックエンティティを持つもの（チェスト・ホッパー・かまどなど）は中身ごと動かす（BDS と同じ。12/8 運営）
        if f & IMMOVABLE != 0 && !matches!(t.kind(r), K::Piston { .. }) {
            return Mov::No;
        }
        match t.kind(r) {
            // 伸びているピストンは押せない
            K::Piston { face, .. } => {
                // 頭は自分の向きの物だけ（下向きのピストンの下に別のピストンの頭があると、引けなくなっていた。BDS 1.26.70.3 は引く）
                if matches!(t.kind(w.get(side(q, face))), K::PistonHead { face: hf, .. } if hf == face) || self.moves.contains_key(&q) {
                    return Mov::No;
                }
            }
            K::PistonHead { .. } | K::Moving => return Mov::No,
            _ => {}
        }
        Mov::Yes(f)
    }

    /// q を、ほかのピストン（me 以外）の段 0 の動きが使うか（動かすブロック・その行き先・伸びる頭の所・壊すブロック）
    fn claimed(&self, q: P, me: P) -> bool {
        self.moves.iter().any(|(&pp, m)| {
            if pp == me || m.step != 0 {
                return false;
            }
            let d = if m.extend { m.face } else { opp(m.face) };
            (m.extend && side(pp, m.face) == q) || m.blocks.iter().any(|&(b, _)| b == q || side(b, d) == q) || m.breaks.iter().any(|&(b, _)| b == q)
        })
    }

    /// 動かすブロックの組み立て（Java の PistonStructureResolver と同じ考え方）
    fn resolve(&mut self, t: &Table, w: &mut dyn World, piston: P, start: P, d: u8, extend: bool) -> Option<(Vec<P>, Vec<P>)> {
        let mut push: Vec<P> = vec![];
        let mut destroy: Vec<P> = vec![];
        match self.movable(t, w, start, piston) {
            Mov::Air => return Some((push, destroy)),
            Mov::Break => {
                if extend {
                    destroy.push(start);
                    return Some((push, destroy));
                }
                return Some((push, destroy));
            }
            Mov::No => return if extend { None } else { Some((push, destroy)) },
            // 引けないものは引かない（押すのは押せる）
            Mov::Yes(f) if !extend && f & NO_PULL != 0 => return Some((push, destroy)),
            Mov::Yes(_) => {}
        }
        if !self.add_line(t, w, piston, start, d, &mut push, &mut destroy) {
            return None;
        }
        let mut i = 0;
        while i < push.len() {
            let q = push[i];
            if t.flags(w.get(q)) & (SLIME | HONEY) != 0 {
                for f in 0..6u8 {
                    if f == d || f == opp(d) {
                        continue;
                    }
                    let n = side(q, f);
                    if push.contains(&n) {
                        continue;
                    }
                    if let Mov::Yes(nf) = self.movable(t, w, n, piston) {
                        // 引けない物（彩釉テラコッタなど）はスライム・ハチミツにも付かない
                        // （BDS 1.26.70.3: スライムの横の彩釉テラコッタは、押すときも付いてこなかった。12/10 までは押すときは付いていた）
                        if nf & NO_PULL != 0 {
                            continue;
                        }
                        if sticks(t.flags(w.get(q)), nf) && !self.add_line(t, w, piston, n, d, &mut push, &mut destroy) {
                            return None;
                        }
                    }
                }
            }
            i += 1;
        }
        Some((push, destroy))
    }

    #[allow(clippy::too_many_arguments)]
    fn add_line(&mut self, t: &Table, w: &mut dyn World, piston: P, o: P, d: u8, push: &mut Vec<P>, destroy: &mut Vec<P>) -> bool {
        let Mov::Yes(_) = self.movable(t, w, o, piston) else { return true };
        if push.contains(&o) {
            return true;
        }
        // 後ろへ、くっつくブロックをたどる
        let mut back: Vec<P> = vec![o];
        let mut cur = o;
        loop {
            let fc = t.flags(w.get(cur));
            if fc & (SLIME | HONEY) == 0 {
                break;
            }
            let prev = side(cur, opp(d));
            let Mov::Yes(fp) = self.movable(t, w, prev, piston) else { break };
            // 引けない物（彩釉テラコッタなど）は後ろから引きずられない（BDS 1.26.70.3: 下へ動くスライムの上の彩釉テラコッタは残る。EU 議会のドア）
            if !sticks(fc, fp) || fp & NO_PULL != 0 || push.contains(&prev) {
                break;
            }
            back.push(prev);
            if back.len() + push.len() > PUSH_LIMIT {
                return false;
            }
            cur = prev;
        }
        if back.len() + push.len() > PUSH_LIMIT {
            return false;
        }
        for q in back.into_iter().rev() {
            push.push(q);
        }
        // 前へ
        let mut n = side(o, d);
        loop {
            match self.movable(t, w, n, piston) {
                Mov::Air => return true,
                Mov::Break => {
                    if !destroy.contains(&n) {
                        destroy.push(n);
                    }
                    return true;
                }
                Mov::No => return false,
                Mov::Yes(_) => {
                    if push.contains(&n) {
                        return true;
                    }
                    if push.len() + 1 > PUSH_LIMIT {
                        return false;
                    }
                    push.push(n);
                    // 前のブロックがくっつくなら、その横も（resolve の続きで見る）
                }
            }
            n = side(n, d);
        }
    }

    /// 信号が変わったピストン
    pub(super) fn piston_power(&mut self, t: &Table, w: &mut dyn World, p: P, sticky: bool, face: u8) {
        if self.moves.contains_key(&p) {
            return;
        }
        let powered = self.power_at(t, w, p, Some(face)) > 0;
        self.piston_go(t, w, p, sticky, face, powered);
    }

    /// 観察者のすぐ後ろのピストン: BDS は観察者が入った次の tick に伸び始める（回路の 2 tick の遅れを待たない）
    pub(super) fn piston_obs(&mut self, t: &Table, w: &mut dyn World, p: P, obs: P) {
        if self.moves.contains_key(&p) {
            return;
        }
        let K::Piston { sticky, face } = t.kind(w.get(p)) else { return };
        // 頭の側からは押さない
        if side(p, face) == obs {
            return;
        }
        self.piston_go(t, w, p, sticky, face, true);
    }

    fn piston_go(&mut self, t: &Table, w: &mut dyn World, p: P, sticky: bool, face: u8, powered: bool) {
        let head = side(p, face);
        let extended = matches!(t.kind(w.get(head)), K::PistonHead { face: hf, .. } if hf == face);
        let now = self.now;
        if powered && !extended {
            let Some((push, destroy)) = self.resolve(t, w, p, head, face, true) else { return };
            let blocks: Vec<(P, u32)> = push.iter().map(|&q| (q, w.get(q))).collect();
            let breaks: Vec<(P, u32)> = destroy.iter().map(|&q| (q, w.get(q))).collect();
            // karo.blockChange（Piston）: 止められたら伸びない
            if crate::script::kevents_blocks::on(crate::script::kevents_blocks::PISTON) {
                let pr = w.get(p);
                if !crate::script::kevents_blocks::piston(w.blocks(), p, pr, &blocks, &breaks, &|q| side(q, face)) {
                    return;
                }
            }
            let be_ps = unload_bes(t, w, blocks.iter().chain(breaks.iter()));
            w.fx(Fx::Be(p, arm_be(p, 1, 0.0, 0.0, sticky, &push, &destroy)));
            // 頭はピストンの位置から出る
            w.fx(Fx::Shove(blocks.iter().copied().chain([(p, 0)]).collect(), face, 0.5, true));
            self.moves.insert(p, Move { extend: true, face, sticky, blocks, breaks, step: 0, bes: vec![], be_ps });
            self.task(now + 1, Task::Piston(p));
        } else if !powered && extended {
            let mut blocks = vec![];
            if sticky {
                let start = side(head, face);
                if let Some((push, _)) = self.resolve(t, w, p, start, opp(face), false) {
                    // 引くときは頭の位置が空くので、頭までの 1 つは動かせる
                    blocks = push.iter().map(|&q| (q, w.get(q))).collect();
                }
                // karo.blockChange（Piston）: 止められたら引かずに縮む
                if crate::script::kevents_blocks::on(crate::script::kevents_blocks::PISTON) {
                    let pr = w.get(p);
                    if !crate::script::kevents_blocks::piston(w.blocks(), p, pr, &blocks, &[], &|q| side(q, opp(face))) {
                        blocks.clear();
                    }
                }
            }
            let attached: Vec<P> = blocks.iter().map(|(q, _)| *q).collect();
            let be_ps = unload_bes(t, w, blocks.iter());
            w.fx(Fx::Be(p, arm_be(p, 3, 1.0, 1.0, sticky, &attached, &[])));
            if !attached.is_empty() {
                w.fx(Fx::Shove(blocks.clone(), opp(face), 0.5, false));
            }
            self.moves.insert(p, Move { extend: false, face, sticky, blocks, breaks: vec![], step: 0, bes: vec![], be_ps });
            self.task(now + 1, Task::Piston(p));
        }
    }

    /// 動きの次の段（1 tick ごと）
    pub(super) fn piston_step(&mut self, t: &Table, w: &mut dyn World, p: P) {
        let Some(mut m) = self.moves.remove(&p) else { return };
        // 決めたあと・動いている途中に、本体が消えた・向きが変わった: まだ動かしていなければ取りやめ、動かしたあとなら
        // 動いているブロックだけ落ち着かせる（頭は piston_lost が片付ける。前は本体が無いまま頭を作っていた #1610）
        let own = is_piston(t, w.get(p), m.face);
        if !own && m.step == 0 {
            return;
        }
        m.step += 1;
        let now = self.now;
        let d = if m.extend { m.face } else { opp(m.face) };
        let head = side(p, m.face);
        match m.step {
            1 => {
                // 決めた tick のあとに、元の所のブロックが壊された・別のブロックに置き換えられたもの（人が壊した・コマンドなど）は動かさない。
                // 前は決めたときのブロックを行き先に作り直したので、動き出す直前に壊すと、拾った物と行き先の物の 2 つに増えた
                // （#1521 で、押し出される棚を壊すと同じ所にまた出てきた）。
                // 同じブロックで状態だけ変わったもの（クロックで光った・消えたオブザーバーなど）は、これまでどおり決めたときの形で動かす
                let mut kept = Vec::with_capacity(m.blocks.len());
                for &(q, r) in &m.blocks {
                    let c = w.get(q);
                    if c == r || state::short(w.blocks(), c) == state::short(w.blocks(), r) {
                        kept.push((q, r));
                    }
                }
                m.blocks = kept;
                // 動かすはずのピストンが、同じ tick に先に伸びた: 動かすと頭だけが元の所に残るので、伸びるほうは取りやめ、
                // 縮むほうは引かずに縮む（伸びたピストンは動かせない）
                let stuck = m.blocks.iter().any(|&(q, _)| match t.kind(w.get(q)) {
                    K::Piston { face, .. } => is_head(t, w.get(side(q, face)), face),
                    _ => false,
                });
                if stuck {
                    if m.extend {
                        w.fx(Fx::Be(p, arm_be(p, 0, 0.0, 0.0, m.sticky, &[], &[])));
                        self.touch(now + 1, p);
                        return;
                    }
                    m.blocks.clear();
                }
                for &(q, r) in &m.breaks {
                    if w.get(q) == r {
                        // 壊れるもの（看板・頭・飾り壺など）のブロックエンティティは Drop で後始末（中身・模様をドロップへ）
                        let be = w.be(q);
                        if be.is_some() {
                            w.set_be(q, None);
                        }
                        self.put(t, w, q, t.air);
                        w.fx(Fx::Drop(q, r, be));
                    }
                }
                // 押されるエンティティ: 進み 1.0（縮むときは引かれるブロックだけ。BDS: 引くときに頭の前の牛は動かない）
                let mut from: Vec<(P, u32)> = m.blocks.clone();
                if m.extend {
                    from.push((p, 0));
                }
                if !from.is_empty() {
                    w.fx(Fx::Shove(from, d, 1.0, m.extend));
                }
                // 動かす物に付いていた物（横の松明など）の支えを確かめ直す
                w.fx(Fx::Support(m.blocks.iter().map(|(q, _)| *q).collect()));
                let dests: Vec<P> = m.blocks.iter().map(|(q, _)| side(*q, d)).collect();
                // 動かすもののブロックエンティティを先に全部読んで、元の所から消す（同じ所に別のものが入ることがある）
                m.bes = carry_bes(w, &m.blocks, d);
                // 元の所を空ける（動かす先でないところ）
                for &(q, _) in &m.blocks {
                    if !dests.contains(&q) && !(m.extend && q == head) {
                        self.put(t, w, q, t.air);
                    }
                }
                if !m.extend {
                    self.put(t, w, head, t.air);
                }
                // 入れ物などが元の所から消えた: 読んでいるコンパレーターを見直す（BDS: 動き始めから 3 tick で消える）
                for &(q, r) in &m.blocks {
                    if t.flags(r) & MEASURABLE != 0 {
                        self.touch(now + 2, q);
                    }
                }
                let moving = state::of(w.blocks(), "minecraft:moving_block", &[]).unwrap_or(t.air);
                for (i, &(_, r)) in m.blocks.iter().enumerate() {
                    let q = dests[i];
                    self.put(t, w, q, moving);
                    let mut be = Compound::new();
                    be.insert("BlockEntityVersion", Value::Int(0));
                    be.insert("expanding", Value::Byte(m.extend as i8));
                    be.insert("id", Value::String("MovingBlock".into()));
                    be.insert("movingBlock", Value::Compound(block_compound(w, r)));
                    be.insert("movingBlockExtra", Value::Compound(block_compound(w, t.air)));
                    if let Some(Some(ent)) = m.bes.get(i) {
                        be.insert("movingEntity", Value::Compound(ent.clone()));
                    }
                    be.insert("pistonPosX", Value::Int(p[0]));
                    be.insert("pistonPosY", Value::Int(p[1]));
                    be.insert("pistonPosZ", Value::Int(p[2]));
                    be.insert("x", Value::Int(q[0]));
                    be.insert("y", Value::Int(q[1]));
                    be.insert("z", Value::Int(q[2]));
                    // ワールドにも書いておく（BDS と同じ）。動いている途中の保存のあとに異常終了しても、起きてから restore_left が元の
                    // ブロックと中身へ戻す。前は中身のある物だけ書いていて、ふつうのブロックは何だったのかが残らなかった
                    w.set_be(q, Some(be.clone()));
                    w.fx(Fx::Be(q, be));
                    self.moving.insert(q, p);
                }
                if m.extend {
                    let name = if m.sticky { "minecraft:sticky_piston_arm_collision" } else { "minecraft:piston_arm_collision" };
                    if let Some(hr) = state::of(w.blocks(), name, &[("facing_direction", V::I(piston_state(m.face)))]) {
                        self.put(t, w, head, hr);
                    }
                }
                // ピストンの本体を見ている観察者は、伸び始め・縮み始めで 1 回ずつ光る（本体のブロックは変わらない。BDS 1.26.70.3: 横・後ろの
                // どちらから見ても、ピストンが動くと決めた tick の 3 tick 後。伸びられなければ光らない。12/24 測定）
                self.seen(t, w, p);
                self.moves.insert(p, m);
                self.task(now + 1, Task::Piston(p));
            }
            2 => {
                w.fx(Fx::Sound(if m.extend { "piston.out" } else { "piston.in" }, p, 0));
                let be = if m.extend { arm_be(p, 2, 1.0, 1.0, m.sticky, &[], &[]) } else { arm_be(p, 0, 0.0, 0.0, m.sticky, &[], &[]) };
                // 落ち着いた形はワールドにも書く（BDS と同じく PistonArm を持つ）
                if own {
                    w.set_be(p, Some(be.clone()));
                    w.fx(Fx::Be(p, be));
                }
                self.moves.insert(p, m);
                self.task(now + 1, Task::Piston(p));
            }
            _ => {
                // 落ち着く
                let mut touched = vec![p, head];
                for (i, &(q, r)) in m.blocks.iter().enumerate() {
                    let dst = side(q, d);
                    self.moving.remove(&dst);
                    let ent = m.bes.get(i).cloned().flatten();
                    if matches!(t.kind(w.get(dst)), K::Moving) {
                        w.set_be(dst, None);
                        self.put(t, w, dst, r);
                        // 動かされたオブザーバーは、着いた所で 1 回光る（BDS 1.26.70.3: 押す・引くどちらも。tools/use-cmp/obsclock.py）。
                        // 光ったまま動かされたものは消す予約をし直す（元の所の予約は別のブロックに当たって消えていた。
                        // 向かい合わせのクロックを押すと、光ったまま止まっていた）
                        if let K::Observer { on, .. } = t.kind(r) {
                            if on {
                                self.task(now + 2, Task::ObsOff(dst));
                            } else if let K::Observer { face, .. } = t.kind(r) {
                                // 着いた tick にすぐ光る（BDS 1.26.70.3: 着いたブロックと光った形が同じ tick に届く。
                                // 2 tick 遅れると、EU 議会のドアの飛行装置で上と下の組の順がずれ、下の組が上の組を引きずり下ろしていた）
                                self.obs_pending.remove(&dst);
                                let r2 = state::set(w.blocks(), r, &[("powered_bit", V::B(true))]);
                                self.put(t, w, dst, r2);
                                self.task(now + 2, Task::ObsOff(dst));
                                self.task(now + 1, Task::LampOn(side(dst, opp(face))));
                                self.task(now + 1, Task::ObsPiston(side(dst, opp(face)), dst));
                            }
                        }
                        if let Some(mut be) = ent {
                            be.0.retain(|(k, _)| k != "forceunpair");
                            w.set_be(dst, Some(be.clone()));
                            w.fx(Fx::Be(dst, be));
                            // かまど・醸造台が燃えていれば続ける
                            w.fx(Fx::Attach(dst));
                        }
                    } else {
                        // 動いている途中で消された: 記録を消し、中身のある物は中身ごと落とす（消えない・増えない）。
                        // その後に置かれたものの中身は消さない
                        if w.be(dst).is_some_and(|b| b.str("id") == Some("MovingBlock")) {
                            w.set_be(dst, None);
                        }
                        if ent.is_some() {
                            w.fx(Fx::Drop(dst, r, ent));
                        }
                    }
                    touched.push(q);
                    touched.push(dst);
                }
                for &(q, _) in &m.breaks {
                    touched.push(q);
                }
                for q in touched {
                    self.moved(q);
                }
                // ピストン自身は落ち着いた次の eval で信号を見直す（BDS: 伸び始めから 4 tick 後に縮み始める）
                self.touch(now + 1, p);
            }
        }
    }

    /// 形が変わった（ピストンで動いた）: 線の形と回路を見直す
    fn moved(&mut self, q: P) {
        let now = self.now;
        self.task(now + 1, Task::Shape(q));
        self.touch(now + 2, q);
    }

    /// この tick に動かし始める（段 0 の）ピストンが運ぶ・壊すブロックエンティティの位置。
    /// 外（mod.rs）が tick の前に開いている画面を閉じて中身をワールドへ書く（伸び始めから 1 tick の間に開かれても増えない）
    pub fn detach_due(&self) -> Vec<P> {
        self.moves.values().filter(|m| m.step == 0).flat_map(|m| m.be_ps.iter().copied()).collect()
    }

    /// 外からの変化で、ピストンの本体か頭が消えた・別の物になった: 相方も消す。
    /// 前は本体だけ消えて頭（piston_arm_collision。見えず、置くのも断られる）が残り、頭を壊しても伸び直していた（#1610）。
    /// BDS 1.26.70.3（手・setblock・fill・爆発・スクリプトのどれでも）: 本体が消えると頭は何も落とさずに消え、
    /// 頭が消える・置き換わると本体が壊れてピストンが 1 つ落ちる（クリエイティブの手だけは落ちない。blocks/mod.rs の broken）
    pub(super) fn piston_lost(&mut self, t: &Table, w: &mut dyn World, p: P, old: u32, new: u32) {
        match t.kind(old) {
            K::Piston { face, .. } if !is_piston(t, new, face) => {
                let head = side(p, face);
                if is_head(t, w.get(head), face) {
                    self.put(t, w, head, t.air);
                    self.moved(head);
                }
            }
            // 頭が消えた・別の物になった: 根元のピストンも壊れる（縮んでいる途中の頭は自分で消すので、ここには来ない）
            K::PistonHead { face, .. } if !is_head(t, new, face) => {
                let base = side(p, opp(face));
                let r = w.get(base);
                if is_piston(t, r, face) {
                    w.set_be(base, None);
                    self.put(t, w, base, t.air);
                    self.moved(base);
                    w.fx(Fx::Drop(base, r, None));
                }
            }
            _ => {}
        }
    }

    /// 動いている途中のまま残った moving_block を、記録（MovingBlock）の元のブロックと中身へ戻す。当たるのは、保存の瞬間に動いていて、
    /// そのあと異常終了した物と、BDS が動いている途中で保存したチャンク（BDS 1.26.70.3 は読むと動きの続きをして着かせる）。
    /// 前は戻す所が無く、見えないのに置けないマスが残り、入れ物の中身も出せなかった（12/24 控えの写しで 22 マス）。
    /// いま動いている物には触らない。戻したら true
    pub fn restore_left(&mut self, t: &Table, w: &mut dyn World, p: P) -> bool {
        if self.moving.contains_key(&p) || !matches!(t.kind(w.get(p)), K::Moving) {
            return false;
        }
        let Some(be) = w.be(p) else { return false };
        if be.str("id") != Some("MovingBlock") {
            return self.restore_arrived(t, w, p, &be);
        }
        let r = be
            .compound("movingBlock")
            .and_then(|m| {
                let name = m.str("name")?;
                let b = w.blocks();
                m.compound("states").and_then(|x| b.find(name, x)).or_else(|| b.default_of(name)).map(|s| s.network_hash)
            })
            .unwrap_or(t.air);
        w.set_be(p, None);
        self.put(t, w, p, r);
        if let Some(ent) = be.compound("movingEntity") {
            let mut ent = ent.clone();
            ent.0.retain(|(k, _)| k != "forceunpair");
            for (k, v) in ["x", "y", "z"].into_iter().zip(p) {
                ent.insert(k, Value::Int(v));
            }
            w.set_be(p, Some(ent.clone()));
            w.fx(Fx::Be(p, ent));
            w.fx(Fx::Attach(p));
        }
        self.moved(p);
        true
    }

    /// ブロックは途中（moving_block）・中身の記録だけ着いたあとの形、で残った入れ物。版 11 までは保存の写しを tick の途中でも取って
    /// いたので、そのあと異常終了するとこうなった（12/24 の測定で 22 個のうち 21 個）。元のブロックの向きや色は記録に無いので、
    /// その入れ物の既定の形に戻す（中身を出せるようにするのが目的）
    fn restore_arrived(&mut self, t: &Table, w: &mut dyn World, p: P, be: &Compound) -> bool {
        let Some(name) = be.str("id").and_then(crate::game::blocks::entity::block_of_be) else { return false };
        let Some(r) = w.blocks().default_of(&format!("minecraft:{name}")).map(|s| s.network_hash) else { return false };
        let be = be.clone();
        w.set_be(p, None);
        self.put(t, w, p, r);
        w.set_be(p, Some(be.clone()));
        w.fx(Fx::Be(p, be));
        w.fx(Fx::Attach(p));
        self.moved(p);
        true
    }

    /// ピストン本体の記録（PistonArm）を、頭があるかどうかに合わせる。動いている途中の保存のあとに異常終了すると、記録だけ前の形
    /// （BDS が保存した物は State 1・3）で残り、腕の無いピストンや、途中で止まった腕に見える。いま動いている物には触らない
    pub fn settle_left(&mut self, t: &Table, w: &mut dyn World, p: P, be: &Compound) {
        if self.moves.contains_key(&p) {
            return;
        }
        let K::Piston { face, sticky, .. } = t.kind(w.get(p)) else { return };
        let want: i8 = if is_head(t, w.get(side(p, face)), face) { 2 } else { 0 };
        if matches!(be.get("State"), Some(Value::Byte(s)) if *s == want) {
            return;
        }
        let v = want as f32 / 2.0;
        let be = arm_be(p, want, v, v, sticky, &[], &[]);
        w.set_be(p, Some(be.clone()));
        w.fx(Fx::Be(p, be));
    }

    /// 動きを全部終わらせる（保存の前）
    pub fn finish_moves(&mut self, t: &Table, w: &mut dyn World) {
        // 中身のある物（シュルカーボックスなど）を壊そうとしているピストンは、まだ何も動かしていなければ取りやめる。
        // 保存のときは開いている画面・ホッパーの分を書き戻せないので、中身が古い形では落とさない。信号が続いていれば、起きたあとに伸び直す
        let now = self.now;
        let hold: Vec<P> = self.moves.iter().filter(|(_, m)| m.step == 0 && m.breaks.iter().any(|(_, r)| t.flags(*r) & HAS_BE != 0)).map(|(p, _)| *p).collect();
        for p in hold {
            self.moves.remove(&p);
            self.touch(now + 1, p);
        }
        for _ in 0..4 {
            let ps: Vec<P> = self.moves.keys().copied().collect();
            if ps.is_empty() {
                break;
            }
            for p in ps {
                self.piston_step(t, w, p);
            }
        }
    }
}

/// 動かす・壊すもののうちブロックエンティティを持つものを、開いている画面ごと閉じてワールドへ書かせる
fn unload_bes<'a>(t: &Table, w: &mut dyn World, list: impl Iterator<Item = &'a (P, u32)>) -> Vec<P> {
    let ps: Vec<P> = list.filter(|(_, r)| t.flags(*r) & HAS_BE != 0).map(|(q, _)| *q).collect();
    if !ps.is_empty() {
        w.fx(Fx::Unload(ps.clone()));
    }
    ps
}

/// 動かすもののブロックエンティティを読み、元の所から消し、行き先の座標に直す。
/// ラージチェストは BDS どおり、相手も一緒に動いても組を解く（動いている間は forceunpair:1。残った相手の側も解く）。
fn carry_bes(w: &mut dyn World, blocks: &[(P, u32)], d: u8) -> Vec<Option<Compound>> {
    let srcs: Vec<P> = blocks.iter().map(|(q, _)| *q).collect();
    let mut bes: Vec<Option<Compound>> = srcs.iter().map(|&q| w.be(q)).collect();
    for (i, be) in bes.iter_mut().enumerate() {
        let Some(be) = be else { continue };
        let q = srcs[i];
        let dst = side(q, d);
        if let (Some(px), Some(pz)) = (be.int("pairx"), be.int("pairz")) {
            be.0.retain(|(k, _)| k != "pairx" && k != "pairz" && k != "pairlead");
            be.insert("forceunpair", Value::Byte(1));
            let pq = [px as i32, q[1], pz as i32];
            if !srcs.contains(&pq) {
                if let Some(mut qb) = w.be(pq) {
                    if qb.int("pairx") == Some(q[0] as i64) && qb.int("pairz") == Some(q[2] as i64) {
                        qb.0.retain(|(k, _)| k != "pairx" && k != "pairz" && k != "pairlead");
                        w.set_be(pq, Some(qb.clone()));
                        w.fx(Fx::Be(pq, qb));
                    }
                }
            }
        }
        // BDS の保存は片側だけ向いている組が多い（向いている側だけ pairx/pairz）: 動かないで自分を向いている隣のチェストも解く
        if be.str("id") == Some("Chest") {
            for pq in [[q[0] + 1, q[1], q[2]], [q[0] - 1, q[1], q[2]], [q[0], q[1], q[2] + 1], [q[0], q[1], q[2] - 1]] {
                if srcs.contains(&pq) {
                    continue;
                }
                if let Some(mut qb) = w.be(pq) {
                    if qb.int("pairx") == Some(q[0] as i64) && qb.int("pairz") == Some(q[2] as i64) {
                        qb.0.retain(|(k, _)| k != "pairx" && k != "pairz" && k != "pairlead");
                        w.set_be(pq, Some(qb.clone()));
                        w.fx(Fx::Be(pq, qb));
                    }
                }
            }
        }
        be.insert("x", Value::Int(dst[0]));
        be.insert("y", Value::Int(dst[1]));
        be.insert("z", Value::Int(dst[2]));
    }
    for (i, &q) in srcs.iter().enumerate() {
        if bes[i].is_some() {
            w.set_be(q, None);
        }
    }
    bes
}

fn is_piston(t: &Table, r: u32, face: u8) -> bool {
    matches!(t.kind(r), K::Piston { face: f, .. } if f == face)
}

fn is_head(t: &Table, r: u32, face: u8) -> bool {
    matches!(t.kind(r), K::PistonHead { face: f, .. } if f == face)
}

enum Mov {
    Air,
    Break,
    No,
    Yes(u16),
}

/// くっつくか（スライムとハチミツはくっつかない）
fn sticks(a: u16, b: u16) -> bool {
    !((a & SLIME != 0 && b & HONEY != 0) || (a & HONEY != 0 && b & SLIME != 0))
}
