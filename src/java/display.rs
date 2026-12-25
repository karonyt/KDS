//! 統合版向けの表示のパケットを Java の形にする（その人へ届いたものを読み替える）。
//! - SetTitle（88）: タイトル・サブタイトル・アクションバー・時間・消す・リセット
//! - BossEvent（74）: ボスバー（出す・消す・割合・題）
//! - SetDisplayObjective（107）・RemoveObjective（106）・SetScore（108）: スコアボード（サイドバー・一覧・名前の下）
//! - MobEffect（28）: 自分の効果のアイコン

use std::collections::HashMap;

use super::codec::{Nbt, W};
use super::data::JavaData;
use crate::proto::io::{Reader, Result};

/// その人に出しているもの
#[derive(Default)]
pub struct Display {
    bars: HashMap<i64, ()>,
    /// 出している目的（名前）
    /// 出している目的と、小さい順か（統合版の sort 0。Java はいつも大きい順なので、値を負にして見せる数を固定の文字にする）
    objectives: HashMap<String, bool>,
    /// スコアの行（統合版の entry id → 持ち主の名前・目的）
    entries: HashMap<i64, (String, String)>,
    /// 自分の効果を全部送り直す（入ったあと・次元を移った／生き返った RESPAWN のあと。Java は RESPAWN で効果を忘れる）
    effects_stale: bool,
}

impl Display {
    /// RESPAWN を送ったら呼ぶ（次の effects_sync で今の効果を全部送る）
    pub fn effects_reset(&mut self) {
        self.effects_stale = true;
    }
}

/// 効果の印（26.3 の ClientboundUpdateMobEffectPacket: 1 ambient・2 粒が見える・4 アイコン・8 blend）。
/// アイコンはいつも出す（統合版は粒を隠してもアイコンは出る）。blend は暗闇だけ（バニラの MobEffect の blendDuration）
fn effect_flags(j: i32, particles: bool, ambient: bool) -> u8 {
    (ambient as u8) | if particles { 2 } else { 0 } | 4 | if j == 32 { 8 } else { 0 }
}

fn update_effect(data: &JavaData, rid: u64, eff: i32, amp: i32, ticks: i32, particles: bool, ambient: bool) -> Option<W> {
    let j = effect(eff)?;
    let mut w = pk(data, "CLIENTBOUND_UPDATE_MOB_EFFECT");
    w.varint(super::ents::eid(rid)).varint(j).varint(amp.max(0)).varint(ticks).u8(effect_flags(j, particles, ambient));
    Some(w)
}

/// 入った直後・RESPAWN のあとに、ゲームの今の効果を全部送る（入る前からの効果・次元を移る前からの効果）
pub fn effects_sync(d: &mut Display, data: &JavaData, rid: u64, effects: &crate::game::effects::Effects) -> Vec<W> {
    if !std::mem::take(&mut d.effects_stale) {
        return vec![];
    }
    effects.list.iter().filter_map(|e| update_effect(data, rid, e.id, e.amplifier, e.ticks, e.particles, e.ambient)).collect()
}

fn pk(data: &JavaData, name: &str) -> W {
    W::packet(data.pid("play", "clientbound", name))
}

/// 文（途中の "%キー" も直す。textc.rs）
fn text(s: &str) -> Nbt {
    super::textc::inline(s)
}

/// 統合版の番号 → Java の uuid（ボスバー）
fn bar_uuid(uid: i64) -> [u8; 16] {
    let mut u = [0u8; 16];
    u[0..8].copy_from_slice(&0x6b61726f_626f7373u64.to_be_bytes());
    u[8..16].copy_from_slice(&uid.to_be_bytes());
    u
}

/// 統合版の効果の番号 → Java の mob_effect の番号（26.3 の jar の MobEffects の登録順）
fn effect(id: i32) -> Option<i32> {
    Some(match id {
        1..=23 => id - 1, // speed〜saturation
        24 => 24,         // levitation（Java は 23 が glowing。統合版に glowing は無い）
        25 => 18,         // fatal_poison → poison
        26 => 28,         // conduit_power
        27 => 27,         // slow_falling
        28 => 30,         // bad_omen
        29 => 31,         // village_hero
        30 => 32,         // darkness
        31 => 33,         // trial_omen
        32 => 35,         // wind_charged
        33 => 36,         // weaving
        34 => 37,         // oozing
        35 => 38,         // infested
        36 => 34,         // raid_omen
        37 => 39,         // breath_of_the_nautilus
        38 => 1,          // freezing（Java 26.3 に無い。鈍化として見せる。速さは属性でも落ちる）
        _ => return None,
    })
}

/// 統合版のパケット（番号 id・読み手 r は番号の後）を読み、Java のパケットを返す。扱わない番号は None。
pub fn handle(d: &mut Display, data: &JavaData, id: u32, r: &mut Reader, own_rid: u64, name_of: &dyn Fn(i64) -> Option<String>) -> Option<Vec<W>> {
    let res: Result<Vec<W>> = (|| {
        let mut out = vec![];
        match id {
            88 => {
                let a = r.vari32()?;
                let t = r.string()?;
                let times = [r.vari32()?, r.vari32()?, r.vari32()?];
                let body = |t: &str, json: bool| if json { super::textc::rawtext(t) } else { text(t) };
                match a {
                    0 | 1 => {
                        let mut w = pk(data, "CLIENTBOUND_CLEAR_TITLES");
                        w.bool(a == 1);
                        out.push(w);
                    }
                    2 | 6 => {
                        let mut w = pk(data, "CLIENTBOUND_SET_TITLE_TEXT");
                        body(&t, a == 6).write(&mut w.0);
                        out.push(w);
                    }
                    3 | 7 => {
                        let mut w = pk(data, "CLIENTBOUND_SET_SUBTITLE_TEXT");
                        body(&t, a == 7).write(&mut w.0);
                        out.push(w);
                    }
                    4 | 8 => {
                        let mut w = pk(data, "CLIENTBOUND_SET_ACTION_BAR_TEXT");
                        body(&t, a == 8).write(&mut w.0);
                        out.push(w);
                    }
                    5 => {
                        let mut w = pk(data, "CLIENTBOUND_SET_TITLES_ANIMATION");
                        w.i32(times[0]).i32(times[1]).i32(times[2]);
                        out.push(w);
                    }
                    _ => {}
                }
            }
            74 => {
                let uid = r.vari64()?;
                let ev = r.varu32()?;
                let uuid = bar_uuid(uid);
                match ev {
                    // 0 出す・4 割合・5 題・7 色（まだ出していなければ出す）
                    0 | 4 | 5 | 7 => {
                        let title = r.string()?;
                        let _filtered = r.string()?;
                        let hp = r.f32()?;
                        let color = r.varu32()?.min(6) as i32;
                        // 統合版は体力が変わるたびに 0（出す）を送り直す（ウィザーの溜め等）。Java は出し直さず割合と題だけ変える
                        if !d.bars.contains_key(&uid) {
                            d.bars.insert(uid, ());
                            let mut w = pk(data, "CLIENTBOUND_BOSS_EVENT");
                            w.uuid(&uuid).varint(0);
                            text(&title).write(&mut w.0);
                            w.f32(hp.clamp(0.0, 1.0)).varint(color).varint(0).u8(0);
                            out.push(w);
                        } else {
                            let mut w = pk(data, "CLIENTBOUND_BOSS_EVENT");
                            w.uuid(&uuid).varint(2).f32(hp.clamp(0.0, 1.0));
                            out.push(w);
                            let mut w = pk(data, "CLIENTBOUND_BOSS_EVENT");
                            w.uuid(&uuid).varint(3);
                            text(&title).write(&mut w.0);
                            out.push(w);
                        }
                    }
                    2 => {
                        if d.bars.remove(&uid).is_some() {
                            let mut w = pk(data, "CLIENTBOUND_BOSS_EVENT");
                            w.uuid(&uuid).varint(1);
                            out.push(w);
                        }
                    }
                    _ => {}
                }
            }
            107 => {
                let slot = r.string()?;
                let obj = r.string()?;
                let disp = r.string()?;
                let _criteria = r.string().unwrap_or_default();
                let asc = r.vari32().unwrap_or(1) == 0;
                let js = match slot.as_str() {
                    "list" => 0,
                    "sidebar" => 1,
                    "belowname" => 2,
                    _ => return Ok(out),
                };
                if !obj.is_empty() {
                    let mut w = pk(data, "CLIENTBOUND_SET_OBJECTIVE");
                    let mode = if d.objectives.contains_key(&obj) { 2 } else { 0 };
                    w.string(&obj).u8(mode);
                    text(&disp).write(&mut w.0);
                    w.varint(0).bool(false);
                    out.push(w);
                    d.objectives.insert(obj.clone(), asc);
                }
                let mut w = pk(data, "CLIENTBOUND_SET_DISPLAY_OBJECTIVE");
                w.varint(js).string(&obj);
                out.push(w);
            }
            106 => {
                let obj = r.string()?;
                if d.objectives.remove(&obj).is_some() {
                    let mut w = pk(data, "CLIENTBOUND_SET_OBJECTIVE");
                    w.string(&obj).u8(1);
                    out.push(w);
                    d.entries.retain(|_, v| v.1 != obj);
                }
            }
            108 => {
                let n = r.varu32()?;
                for _ in 0..n.min(512) {
                    let kind = r.varu32()?;
                    let _kname = r.string()?;
                    let eid = r.vari64()?;
                    match kind {
                        0 => {
                            let _has = r.bool()?;
                            let _obj = r.string()?;
                            if let Some((owner, obj)) = d.entries.remove(&eid) {
                                let mut w = pk(data, "CLIENTBOUND_RESET_SCORE");
                                w.string(&owner).bool(true).string(&obj);
                                out.push(w);
                            }
                        }
                        1 | 2 | 3 => {
                            let obj = r.string()?;
                            let score = r.i32()?;
                            let owner = match kind {
                                3 => r.string()?,
                                _ => {
                                    let u = r.vari64()?;
                                    name_of(u).unwrap_or_else(|| format!("#{u}"))
                                }
                            };
                            let Some(&asc) = d.objectives.get(&obj) else { continue };
                            let mut w = pk(data, "CLIENTBOUND_SET_SCORE");
                            if asc {
                                // 小さい順: 並びは負の値で、見せる数は本当の値（number_format fixed）
                                w.string(&owner).string(&obj).varint(score.saturating_neg()).bool(false).bool(true).varint(2);
                                text(&score.to_string()).write(&mut w.0);
                            } else {
                                w.string(&owner).string(&obj).varint(score).bool(false).bool(false);
                            }
                            out.push(w);
                            d.entries.insert(eid, (owner, obj));
                        }
                        _ => return Ok(out),
                    }
                }
            }
            28 => {
                let rid = r.varu64()?;
                let op = r.u8()?;
                let eff = r.vari32()?;
                let amp = r.vari32()?;
                let particles = r.bool()?;
                let ticks = r.vari32()?;
                let _tick = r.varu64().unwrap_or(0);
                let ambient = r.bool().unwrap_or(false);
                if rid != own_rid {
                    return Ok(out);
                }
                let Some(j) = effect(eff) else { return Ok(out) };
                if op == 3 {
                    let mut w = pk(data, "CLIENTBOUND_REMOVE_MOB_EFFECT");
                    w.varint(super::ents::eid(rid)).varint(j);
                    out.push(w);
                } else if let Some(w) = update_effect(data, rid, eff, amp, ticks, particles, ambient) {
                    out.push(w);
                }
            }
            _ => return Err(crate::proto::io::DecodeError("扱わない".into())),
        }
        Ok(out)
    })();
    match (id, res) {
        (88 | 74 | 107 | 106 | 108 | 28, Ok(v)) => Some(v),
        (88 | 74 | 107 | 106 | 108 | 28, Err(_)) => Some(vec![]),
        _ => None,
    }
}
