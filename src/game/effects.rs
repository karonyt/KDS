//! 効果（エフェクト）: 持っている効果・時間切れ・毎 tick の働き・MobEffect パケット・保存。
//! 番号と働きは dragonfly の entity/effect/（register.go と各効果）にそろえる。
//! 付ける・消すは `Session::add_effect` / `Session::remove_effect`（コマンド /effect からも使う）。

use crate::proto::io::Writer;
use crate::proto::nbt::{Compound, Value};
use crate::proto::packets::packet;

pub const SPEED: i32 = 1;
pub const SLOWNESS: i32 = 2;
pub const HASTE: i32 = 3;
pub const MINING_FATIGUE: i32 = 4;
pub const STRENGTH: i32 = 5;
pub const INSTANT_HEALTH: i32 = 6;
pub const INSTANT_DAMAGE: i32 = 7;
pub const JUMP_BOOST: i32 = 8;
pub const NAUSEA: i32 = 9;
pub const REGENERATION: i32 = 10;
pub const RESISTANCE: i32 = 11;
pub const FIRE_RESISTANCE: i32 = 12;
pub const WATER_BREATHING: i32 = 13;
pub const INVISIBILITY: i32 = 14;
pub const BLINDNESS: i32 = 15;
pub const NIGHT_VISION: i32 = 16;
pub const HUNGER: i32 = 17;
pub const WEAKNESS: i32 = 18;
pub const POISON: i32 = 19;
pub const WITHER: i32 = 20;
pub const HEALTH_BOOST: i32 = 21;
pub const ABSORPTION: i32 = 22;
pub const SATURATION: i32 = 23;
pub const LEVITATION: i32 = 24;
pub const FATAL_POISON: i32 = 25;
pub const CONDUIT_POWER: i32 = 26;
pub const SLOW_FALLING: i32 = 27;
pub const BAD_OMEN: i32 = 28;
/// 村の英雄（村人の値段が下がる。mobs/trade.rs）
pub const VILLAGE_HERO: i32 = 29;
pub const DARKNESS: i32 = 30;
// 1.21 からの効果（番号は BDS 1.26.66 の commands.json の Effect の並び = 番号の順）
pub const TRIAL_OMEN: i32 = 31;
pub const WIND_CHARGED: i32 = 32;
pub const WEAVING: i32 = 33;
pub const OOZING: i32 = 34;
pub const INFESTED: i32 = 35;
pub const RAID_OMEN: i32 = 36;
pub const BREATH_OF_THE_NAUTILUS: i32 = 37;
/// 凍結（1.26.70。番号は BDS 1.26.70.3 の MobEffect で見た 12/9）
pub const FREEZING: i32 = 38;
/// 凍え切るまでの tick（BDS 1.26.70: 1 tick に 1/140 ずつ）
pub const FREEZE_FULL: u8 = 140;

/// 効果の名前（/effect・食べ物の表の名前）→ 番号。
pub fn id_of(name: &str) -> Option<i32> {
    let n = name.trim_start_matches("minecraft:");
    Some(match n {
        "speed" => SPEED,
        "slowness" => SLOWNESS,
        "haste" => HASTE,
        "mining_fatigue" => MINING_FATIGUE,
        "strength" => STRENGTH,
        "instant_health" => INSTANT_HEALTH,
        "instant_damage" => INSTANT_DAMAGE,
        "jump_boost" => JUMP_BOOST,
        "nausea" => NAUSEA,
        "regeneration" => REGENERATION,
        "resistance" => RESISTANCE,
        "fire_resistance" => FIRE_RESISTANCE,
        "water_breathing" => WATER_BREATHING,
        "invisibility" => INVISIBILITY,
        "blindness" => BLINDNESS,
        "night_vision" => NIGHT_VISION,
        "hunger" => HUNGER,
        "weakness" => WEAKNESS,
        "poison" => POISON,
        "wither" => WITHER,
        "health_boost" => HEALTH_BOOST,
        "absorption" => ABSORPTION,
        "saturation" => SATURATION,
        "levitation" => LEVITATION,
        "fatal_poison" => FATAL_POISON,
        "conduit_power" => CONDUIT_POWER,
        "slow_falling" => SLOW_FALLING,
        "darkness" => DARKNESS,
        "bad_omen" => BAD_OMEN,
        "village_hero" => VILLAGE_HERO,
        "trial_omen" => TRIAL_OMEN,
        "wind_charged" => WIND_CHARGED,
        "weaving" => WEAVING,
        "oozing" => OOZING,
        "infested" => INFESTED,
        "raid_omen" => RAID_OMEN,
        "breath_of_the_nautilus" => BREATH_OF_THE_NAUTILUS,
        "freezing" => FREEZING,
        _ => return None,
    })
}

/// すぐ効いて残らない効果。
pub fn is_instant(id: i32) -> bool {
    matches!(id, INSTANT_HEALTH | INSTANT_DAMAGE | SATURATION)
}

/// 効果の色（粒の色。dragonfly の RGBA）。
fn colour(id: i32) -> [u8; 3] {
    match id {
        SPEED => [0x33, 0xeb, 0xff],
        SLOWNESS => [0x8b, 0xaf, 0xe0],
        HASTE => [0xd9, 0xc0, 0x43],
        MINING_FATIGUE => [0x4a, 0x42, 0x17],
        STRENGTH => [0xff, 0xc7, 0x00],
        JUMP_BOOST => [0xfd, 0xff, 0x84],
        NAUSEA => [0x55, 0x1d, 0x4a],
        REGENERATION => [0xcd, 0x5c, 0xab],
        RESISTANCE => [0x91, 0x46, 0xf0],
        FIRE_RESISTANCE => [0xff, 0x99, 0x00],
        WATER_BREATHING => [0x98, 0xda, 0xc0],
        INVISIBILITY => [0xf6, 0xf6, 0xf6],
        BLINDNESS => [0x1f, 0x1f, 0x23],
        NIGHT_VISION => [0xc2, 0xff, 0x66],
        HUNGER => [0x58, 0x76, 0x53],
        WEAKNESS => [0x48, 0x4d, 0x48],
        POISON | FATAL_POISON => [0x87, 0xa3, 0x63],
        WITHER => [0x73, 0x61, 0x56],
        HEALTH_BOOST => [0xf8, 0x7d, 0x23],
        ABSORPTION => [0x25, 0x52, 0xa5],
        LEVITATION => [0xce, 0xff, 0xff],
        CONDUIT_POWER => [0x1d, 0xc2, 0xd1],
        SLOW_FALLING => [0xf3, 0xcf, 0xb9],
        DARKNESS => [0x29, 0x27, 0x21],
        BAD_OMEN => [0x0b, 0x61, 0x38],
        VILLAGE_HERO => [0x44, 0xff, 0x44],
        TRIAL_OMEN => [0x16, 0xa6, 0xa6],
        WIND_CHARGED => [0xbd, 0xc9, 0xff],
        WEAVING => [0x78, 0x69, 0x5a],
        OOZING => [0x99, 0xff, 0xa3],
        INFESTED => [0x8c, 0x9b, 0x8c],
        RAID_OMEN => [0xde, 0x40, 0x58],
        BREATH_OF_THE_NAUTILUS => [0x00, 0x88, 0xcc],
        FREEZING => [0xa8, 0xd8, 0xf0],
        // 瞬時回復・瞬時ダメージ（BDS 1.26.66 のスプラッシュの色で確かめた。無いと水の色で割れていた）
        INSTANT_HEALTH => [0xf8, 0x24, 0x23],
        INSTANT_DAMAGE => [0xa9, 0x65, 0x6a],
        _ => [0x38, 0x5d, 0xc6],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub id: i32,
    /// 強さ（0 = I）
    pub amplifier: i32,
    /// 残りの tick（-1 = ずっと）
    pub ticks: i32,
    /// 付いてから数えた tick（再生・毒の間隔に使う）
    pub age: u32,
    pub particles: bool,
    pub ambient: bool,
}

impl Effect {
    pub fn level(&self) -> i32 {
        self.amplifier + 1
    }
}

/// 効果が働いた結果（体のほうで処理する）。
#[derive(Default, Debug)]
pub struct Applied {
    pub heal: f32,
    /// (ダメージ, 死因, 体力 1 で止まる＝ふつうの毒)
    pub hurt: Vec<(f32, &'static str, bool)>,
    pub exhaust: f32,
    /// 満腹度・隠し満腹度を足す
    pub saturate: Option<(i32, f32)>,
}

#[derive(Default, Clone, Debug)]
pub struct Effects {
    pub list: Vec<Effect>,
    /// 速さの元（minecraft:movement の値。スクリプトの EntityMovementComponent.setCurrentValue）。None = 0.1（バニラ）
    pub move_base: Option<f32>,
    /// プレイヤーの速さをスクリプトが書き換えた値（setCurrentValue）。効果を掛けずにこの値そのものになり、
    /// 移動速度上昇・低下の効果が付く／外れると消えて「0.1 × 効果」へ戻る（BDS 1.26.70.3 で測った: 0.3 に書く → 0.3、
    /// 移動速度上昇 II を付ける → 0.14、低下 I も → 0.119、0.5 に書く → 0.5、低下を外す → 0.14、上昇も外す → 0.1）
    pub move_set: Option<f32>,
    /// 凍え（0〜FREEZE_FULL）。凍結の効果がある間 1 tick に 1 増え、切れると 2 ずつ減る。凍え切ると 40 tick ごとに 1.5 のダメージ
    pub freeze: u8,
    /// プレイヤーが走っている（移動の速さに走りの修正 ×1.3 を掛け、修正の並びにも入れる。モブは常に false）
    pub sprinting: bool,
}

impl Effects {
    pub fn get(&self, id: i32) -> Option<&Effect> {
        self.list.iter().find(|e| e.id == id)
    }
    pub fn has(&self, id: i32) -> bool {
        self.get(id).is_some()
    }
    pub fn level(&self, id: i32) -> i32 {
        self.get(id).map(|e| e.level()).unwrap_or(0)
    }

    /// 付ける。今あるものより弱い・短いなら付けない（dragonfly の EffectManager.Add と同じ）。
    /// 付いた（置き換えた）なら、外した古いものと一緒に返す。
    pub fn add(&mut self, e: Effect) -> Option<(Effect, Option<Effect>)> {
        if let Some(i) = self.list.iter().position(|x| x.id == e.id) {
            let ex = &self.list[i];
            if ex.amplifier > e.amplifier || (ex.amplifier == e.amplifier && (ex.ticks < 0 || (e.ticks >= 0 && ex.ticks > e.ticks))) {
                return None;
            }
            let old = std::mem::replace(&mut self.list[i], e.clone());
            return Some((e, Some(old)));
        }
        self.list.push(e.clone());
        Some((e, None))
    }

    pub fn remove(&mut self, id: i32) -> Option<Effect> {
        let i = self.list.iter().position(|x| x.id == id)?;
        Some(self.list.remove(i))
    }

    /// 1 tick 進める。時間切れで外れたものを返す。
    pub fn tick(&mut self, health: f32, out: &mut Applied) -> Vec<Effect> {
        let mut ended = vec![];
        self.list.retain_mut(|e| {
            if e.ticks == 0 {
                ended.push(e.clone());
                return false;
            }
            let lvl = e.level();
            // 間隔は「残り時間」で数える（Java・BDS と同じ。5 秒のウィザー I は残り 80・40 の 2 回、毒 I は 100・75・50・25 の 4 回、
            // 再生 I は 100・50 の 2 回。BDS 1.26.66 で測った 12/8）。無期限は経った時間で数える
            let k = if e.ticks > 0 { e.ticks as u32 } else { e.age };
            match e.id {
                REGENERATION => {
                    let iv = (50 >> (lvl - 1).clamp(0, 31)).max(1) as u32;
                    if k % iv == 0 {
                        out.heal += 1.0;
                    }
                }
                POISON => {
                    let iv = (25 >> (lvl - 1).clamp(0, 31)).max(1) as u32;
                    if k % iv == 0 && health > 1.0 {
                        out.hurt.push((1.0, "death.attack.magic", true));
                    }
                }
                FATAL_POISON => {
                    let iv = (25 >> (lvl - 1).clamp(0, 31)).max(1) as u32;
                    if k % iv == 0 {
                        out.hurt.push((1.0, "death.attack.magic", false));
                    }
                }
                WITHER => {
                    let iv = (80 >> lvl.clamp(0, 31)).max(1) as u32;
                    if k % iv == 0 {
                        out.hurt.push((1.0, "death.attack.wither", false));
                    }
                }
                HUNGER => out.exhaust += 0.005 * lvl as f32,
                // 満腹: 続く間、毎 tick 満腹度を段の分だけ足す（BDS 1.26.70.3: スクリプトの 5 tick・段 0 で 5 → 10。隠し満腹度は 0 のまま）
                SATURATION => out.saturate = Some((lvl, 0.0)),
                _ => {}
            }
            e.age += 1;
            if e.ticks > 0 {
                e.ticks -= 1;
            }
            true
        });
        ended
    }

    /// 凍えを 1 tick 進める（燃えている間は増えない）。変わったら true。凍え切っていて 40 tick の区切りならダメージを out に入れる。
    /// BDS 1.26.70.3 で測った（12/9）: 強さ 0 で 140 tick かけて凍え切り、そのあと 40 tick ごとに 1.5。解ける速さは未確認（粉雪と同じ 2 にした）
    pub fn tick_freeze(&mut self, on_fire: bool, tick: u64, out: &mut Applied) -> bool {
        self.tick_freeze_in(false, on_fire, tick, out)
    }
    /// snow: 粉雪に入っている（凍え方は同じで、傷は 1。BDS 1.26.70.3 の模擬プレイヤーで測った 12/22: 169 tick めから 40 tick ごと）
    pub fn tick_freeze_in(&mut self, snow: bool, on_fire: bool, tick: u64, out: &mut Applied) -> bool {
        let before = self.freeze;
        let fx = self.has(FREEZING);
        if fx || snow {
            if !on_fire && self.freeze < FREEZE_FULL {
                self.freeze += 1;
            }
        } else {
            self.freeze = self.freeze.saturating_sub(2);
        }
        if self.freeze >= FREEZE_FULL && tick % 40 == 0 {
            out.hurt.push((if fx { 1.5 } else { 1.0 }, "death.attack.freeze", true));
        }
        self.freeze != before
    }

    /// 見える効果の並び（metadata 131 = VisibleMobEffects）。粒を出す効果を番号の小さい順に、1 つ 7 ビット（番号 × 2 + ビーコンの効果なら 1）で
    /// 上から詰める。BDS 1.26.70.3: 速さ = 2・速さと毒 = 294・速さと力と毒 = 34086・粒なしの暗視は入らない・全部消すと 0。
    /// 12/10 までは昔の 8・9 番（色・環境）を送っていた。今の BDS はそれを送らないので、実機では粒が出ていなかったはず（実機未確認）。
    pub fn visible(&self) -> i64 {
        let mut ids: Vec<(i32, bool)> = self.list.iter().filter(|e| e.particles && e.id > 0 && e.id < 64).map(|e| (e.id, e.ambient)).collect();
        ids.sort();
        ids.dedup_by_key(|x| x.0);
        ids.iter().take(8).fold(0i64, |acc, &(id, amb)| (acc << 7) | ((id as i64) << 1) | amb as i64)
    }

    /// 粒の色と「ビーコンの効果だけか」（昔の metadata の EffectColor・EffectAmbience。今は Java 版のクライアントへ送るときだけ使う）。
    pub fn colour(&self) -> (i32, bool) {
        let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
        let mut ambient = true;
        for e in self.list.iter().filter(|e| e.particles) {
            let c = colour(e.id);
            r += c[0] as u32;
            g += c[1] as u32;
            b += c[2] as u32;
            n += 1;
            ambient &= e.ambient;
        }
        if n == 0 {
            return (0, false);
        }
        let argb = (0xffu32 << 24) | ((r / n) << 16) | ((g / n) << 8) | (b / n);
        (argb as i32, ambient)
    }

    /// 体力の最大（体力増強 1 段で +4。dragonfly の health_boost）
    pub fn max_health(&self) -> f32 {
        20.0 + 4.0 * self.level(HEALTH_BOOST) as f32
    }

    /// 死んだときに起きる効果（風の力・機織り・滲み出し）。番号と強さ。
    pub fn on_death(&self) -> Vec<(i32, i32)> {
        self.list.iter().filter(|e| matches!(e.id, WIND_CHARGED | WEAVING | OOZING)).map(|e| (e.id, e.amplifier)).collect()
    }

    /// 移動の速さの修正（UpdateAttributes の minecraft:movement に付ける）。BDS 1.26.70.3 で測った:
    /// 上昇は MovementSpeed 0.2×レベル・低下は MovementSlowdown −0.15×レベル（どちらも演算 2・相手 2）。
    /// スクリプトが速さを書いた間（move_set）は付けない
    pub fn movement_mods(&self) -> Vec<crate::proto::packets::AttrMod> {
        let mut v = vec![];
        // 走っている間は「Sprinting speed boost」を先頭に付ける（BDS 1.26.70.3: 走り始め・効果の付け直しなど、走っている間に送る
        // minecraft:movement には必ずこれが入る。無い値を送ると、クライアントは走りの修正を外して走りが止まる）
        if self.sprinting {
            v.push(crate::proto::packets::AttrMod { id: "d208fc00-42aa-4aad-9276-d5446530de43", name: "Sprinting speed boost", amount: 0.3 });
        }
        if self.move_set.is_some() {
            return v;
        }
        let s = self.level(SPEED);
        if s > 0 {
            v.push(crate::proto::packets::AttrMod { id: "91aeaa56-376b-4498-935b-2f7f68070635", name: "MovementSpeed", amount: 0.2 * s as f32 });
        }
        let sl = self.level(SLOWNESS);
        if sl > 0 {
            v.push(crate::proto::packets::AttrMod { id: "7107de5e-7ce8-4030-940e-514c1f160890", name: "MovementSlowdown", amount: -0.15 * sl as f32 });
        }
        v
    }

    /// 移動の速さ（minecraft:movement、基本 0.1）。dragonfly の speed/slowness と同じ掛け方。
    pub fn movement(&self) -> f32 {
        let mut v = self.move_base.unwrap_or(0.1);
        if let Some(set) = self.move_set {
            v = set;
        } else {
            let s = self.level(SPEED);
            if s > 0 {
                v *= 1.0 + s as f32 * 0.2;
            }
            let sl = self.level(SLOWNESS);
            if sl > 0 {
                v *= (1.0 - sl as f32 * 0.15).max(0.00001);
            }
        }
        // 走り: ×1.3（BDS 1.26.70.3: 0.13・上昇 I と 0.156）
        if self.sprinting {
            v *= 1.3;
        }
        // 凍え: 凍え切ると半分（BDS 1.26.70: 0.1 が 1 tick に 0.05/140 ずつ減って 0.05 で止まる）
        if self.freeze > 0 {
            v *= 1.0 - 0.5 * self.freeze as f32 / FREEZE_FULL as f32;
        }
        v
    }

    /// BDS の ActiveEffects と同じ形で保存する。
    pub fn to_nbt(&self) -> Option<Value> {
        if self.list.is_empty() {
            return None;
        }
        let l = self
            .list
            .iter()
            .map(|e| {
                let mut c = Compound::new();
                c.insert("Id", Value::Byte(e.id as i8));
                c.insert("Amplifier", Value::Byte(e.amplifier as i8));
                c.insert("Duration", Value::Int(e.ticks));
                c.insert("DurationEasy", Value::Int(e.ticks));
                c.insert("DurationNormal", Value::Int(e.ticks));
                c.insert("DurationHard", Value::Int(e.ticks));
                c.insert("Ambient", Value::Byte(e.ambient as i8));
                c.insert("ShowParticles", Value::Byte(e.particles as i8));
                c.insert("DisplayOnScreenTextureAnimation", Value::Byte(0));
                Value::Compound(c)
            })
            .collect();
        Some(Value::List(10, l))
    }

    pub fn from_nbt(c: &Compound) -> Self {
        let mut out = Effects::default();
        if let Some(Value::List(_, l)) = c.get("ActiveEffects") {
            for v in l {
                let Value::Compound(e) = v else { continue };
                let (Some(id), Some(amp), Some(ticks)) = (e.int("Id"), e.int("Amplifier"), e.int("Duration")) else { continue };
                let id = id as i32;
                if is_instant(id) || ticks == 0 {
                    continue;
                }
                out.list.push(Effect {
                    id,
                    amplifier: (amp as i32).clamp(0, 255),
                    ticks: ticks as i32,
                    age: 0,
                    particles: e.int("ShowParticles").unwrap_or(1) != 0,
                    ambient: e.int("Ambient").unwrap_or(0) != 0,
                });
            }
        }
        out
    }
}

/// MobEffect（1 = 付ける、2 = 変える、3 = 消す）。packet/mob_effect.go
pub fn mob_effect(rid: u64, op: u8, e: &Effect, tick: u64) -> Vec<u8> {
    packet(28, |w: &mut Writer| {
        w.varu64(rid).u8(op).vari32(e.id).vari32(e.amplifier).bool(e.particles).vari32(e.ticks).varu64(tick).bool(e.ambient);
    })
}

pub fn mob_effect_remove(rid: u64, id: i32, tick: u64) -> Vec<u8> {
    packet(28, |w: &mut Writer| {
        w.varu64(rid).u8(3).vari32(id).vari32(0).bool(false).vari32(0).varu64(tick).bool(false);
    })
}

/// ポーションの meta（統合版の番号）→ 効果（番号・強さ・tick）。即時のものは tick 1。
pub fn potion_effects(meta: u32) -> Vec<(i32, i32, i32)> {
    let s = |x: i32| x * 20;
    match meta {
        5 => vec![(NIGHT_VISION, 0, s(180))],
        6 => vec![(NIGHT_VISION, 0, s(480))],
        7 => vec![(INVISIBILITY, 0, s(180))],
        8 => vec![(INVISIBILITY, 0, s(480))],
        9 => vec![(JUMP_BOOST, 0, s(180))],
        10 => vec![(JUMP_BOOST, 0, s(480))],
        11 => vec![(JUMP_BOOST, 1, s(90))],
        12 => vec![(FIRE_RESISTANCE, 0, s(180))],
        13 => vec![(FIRE_RESISTANCE, 0, s(480))],
        14 => vec![(SPEED, 0, s(180))],
        15 => vec![(SPEED, 0, s(480))],
        16 => vec![(SPEED, 1, s(90))],
        17 => vec![(SLOWNESS, 0, s(90))],
        18 => vec![(SLOWNESS, 0, s(240))],
        19 => vec![(WATER_BREATHING, 0, s(180))],
        20 => vec![(WATER_BREATHING, 0, s(480))],
        21 => vec![(INSTANT_HEALTH, 0, 1)],
        22 => vec![(INSTANT_HEALTH, 1, 1)],
        23 => vec![(INSTANT_DAMAGE, 0, 1)],
        24 => vec![(INSTANT_DAMAGE, 1, 1)],
        25 => vec![(POISON, 0, s(45))],
        26 => vec![(POISON, 0, s(120))],
        27 => vec![(POISON, 1, 450)],
        28 => vec![(REGENERATION, 0, s(45))],
        29 => vec![(REGENERATION, 0, s(120))],
        30 => vec![(REGENERATION, 1, 450)],
        31 => vec![(STRENGTH, 0, s(180))],
        32 => vec![(STRENGTH, 0, s(480))],
        33 => vec![(STRENGTH, 1, s(90))],
        34 => vec![(WEAKNESS, 0, s(90))],
        35 => vec![(WEAKNESS, 0, s(240))],
        36 => vec![(WITHER, 1, s(40))],
        37 => vec![(SLOWNESS, 3, s(20)), (RESISTANCE, 2, s(20))],
        38 => vec![(SLOWNESS, 3, s(40)), (RESISTANCE, 2, s(40))],
        39 => vec![(SLOWNESS, 5, s(20)), (RESISTANCE, 3, s(20))],
        40 => vec![(SLOW_FALLING, 0, s(90))],
        41 => vec![(SLOW_FALLING, 0, s(240))],
        42 => vec![(SLOWNESS, 3, s(20))],
        // 1.21 の 4 種（風の力・機織り・滲み出し・虫食い。3 分）
        43 => vec![(WIND_CHARGED, 0, s(180))],
        44 => vec![(WEAVING, 0, s(180))],
        45 => vec![(OOZING, 0, s(180))],
        46 => vec![(INFESTED, 0, s(180))],
        // 凍結（1.26.70。奇妙なポーション + 氷の玉。BDS 1.26.70.3 でスプラッシュを浴びて MobEffect 強さ 0・900 tick を見た 12/9）
        47 => vec![(FREEZING, 0, s(45))],
        _ => vec![],
    }
}

/// ポーションの色（効果の色の平均。水は青）
pub fn potion_colour(meta: u32) -> i32 {
    let fx = potion_effects(meta);
    if fx.is_empty() {
        return 0xff38_5dc6u32 as i32;
    }
    let n = fx.len() as u32;
    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
    for (id, _, _) in &fx {
        let c = colour(*id);
        r += c[0] as u32;
        g += c[1] as u32;
        b += c[2] as u32;
    }
    ((0xffu32 << 24) | ((r / n) << 16) | ((g / n) << 8) | (b / n)) as i32
}
