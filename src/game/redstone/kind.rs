//! ブロックの状態 → レッドストーンの部品の種類（起動時に一度だけ作る表）。
//!
//! 面の番号は統合版と同じ（0 下・1 上・2 北・3 南・4 西・5 東）。
//! 向きの決まり（12/6 BDS 1.26.66 で確かめた）:
//! - リピーター・コンパレーター: minecraft:cardinal_direction が「入力の側」。出力はその反対（west なら西から入って東へ出す）。
//! - たいまつ: torch_facing_direction が支えの側（west = 西のブロックに付く。top = 下のブロックの上）。
//! - 観察者: minecraft:facing_direction が見ている側。出力はその反対。
//! - ピストン: facing_direction は 0 下・1 上・2 南・3 北・4 東・5 西（横だけ反対）。押す向きの面の番号に直して持つ。
//! - レバー: lever_direction の up_* は下のブロックの上、down_* は上のブロックの下、north などは南のブロックに付いて北を向く。
//! - ボタン: facing_direction が向いている面。支えはその反対。

use crate::data::Blocks;
use crate::game::blocks::state;
use crate::game::items::Tables;
use std::collections::HashMap;

pub type P = [i32; 3];

/// 速いハッシュ（位置と状態の番号だけを入れる。外から入る値ではないので乱数の種は要らない）
#[derive(Default, Clone, Copy)]
pub struct Fx64(u64);
impl std::hash::Hasher for Fx64 {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for &x in b {
            self.write_u64(x as u64);
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_i32(&mut self, v: i32) {
        self.write_u64(v as u32 as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}
pub type Bh = std::hash::BuildHasherDefault<Fx64>;
pub type Map<K, V> = std::collections::HashMap<K, V, Bh>;
pub type Set<K> = std::collections::HashSet<K, Bh>;

pub const FACE_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

pub fn side(p: P, f: u8) -> P {
    match f {
        0 => [p[0], p[1] - 1, p[2]],
        1 => [p[0], p[1] + 1, p[2]],
        2 => [p[0], p[1], p[2] - 1],
        3 => [p[0], p[1], p[2] + 1],
        4 => [p[0] - 1, p[1], p[2]],
        _ => [p[0] + 1, p[1], p[2]],
    }
}

pub fn opp(f: u8) -> u8 {
    f ^ 1
}

/// 水平の 4 面（北・東・南・西。ワイヤーの形の順）
pub const HORIZ: [u8; 4] = [2, 5, 3, 4];

fn face_of(name: &str) -> Option<u8> {
    FACE_NAMES.iter().position(|x| *x == name).map(|i| i as u8)
}

/// 感圧板の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plate {
    /// 木（物とモブと人）
    Wood,
    /// 石（モブと人）
    Stone,
    /// 軽量（金）: 数で強さ
    Light,
    /// 重量（鉄）: 数/10 で強さ
    Heavy,
    /// ディテクターレール（トロッコだけ。状態は rail_data_bit）
    Detector,
}

/// 部品の種類と、状態から読んだ値
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    Other,
    Wire { power: u8 },
    Torch { lit: bool, att: u8 },
    /// inp = 入力の側の面、delay = 1〜4（レッドストーン tick）
    Repeater { on: bool, inp: u8, delay: u8 },
    Comparator { on: bool, inp: u8, sub: bool },
    Lever { on: bool, att: u8 },
    Button { on: bool, att: u8, wood: bool },
    PressurePlate { power: u8, kind: Plate },
    RsBlock,
    /// face = 見ている側
    Observer { face: u8, on: bool },
    Daylight { power: u8, inverted: bool },
    Hook { on: bool, att: u8 },
    Target { power: u8 },
    /// 書見台（めくった直後の powered_bit。横へ弱く、下へ強く 15）
    Lectern { on: bool },
    Lamp { lit: bool },
    /// face = 押す向き
    Piston { sticky: bool, face: u8 },
    /// ピストンの頭（piston_arm_collision）。face = 押す向き
    PistonHead { sticky: bool, face: u8 },
    Door { open: bool, upper: bool },
    Trapdoor { open: bool },
    Gate { open: bool },
    Note,
    Tnt,
    Rail { on: bool, activator: bool },
    /// 普通のレール（信号で T 字の向きが変わる。blocks/rail.rs）
    PlainRail,
    Hopper { locked: bool },
    Dispenser { on: bool, dropper: bool },
    CmdBlock,
    Bulb { lit: bool, powered: bool },
    /// 棚（信号で powered_bit。同じ向きの通電した隣とつながる）
    Shelf { on: bool },
    Bell,
    /// 口が動く頭（エンダードラゴン・ピグリン。信号で BE の DoingAnimation）
    Skull,
    Moving,
    /// 振動を感じている（sculk_sensor_phase = 1）スカルクセンサー。強さは mobs/sculk.rs の power_at
    Sculk,
    /// 大きなドリップリーフの葉（big_dripleaf_head = 1）。信号を受けている間は傾かず、傾いていれば戻る（ticking/dripleaf.rs）
    Dripleaf,
}

impl K {
    /// 信号を出す部品（線・中継・比較を除く）
    pub fn is_source(self) -> bool {
        matches!(self, K::Torch { .. } | K::Lever { .. } | K::Button { .. } | K::PressurePlate { .. } | K::RsBlock | K::Observer { .. } | K::Daylight { .. } | K::Hook { .. } | K::Target { .. } | K::Lectern { .. } | K::Sculk)
    }
    /// 遅れを持つ部品（キャパシタ）
    pub fn is_capacitor(self) -> bool {
        matches!(self, K::Torch { .. } | K::Repeater { .. } | K::Comparator { .. })
    }
    /// 信号を受けて動く部品
    pub fn is_consumer(self) -> bool {
        matches!(
            self,
            K::Lamp { .. } | K::Piston { .. } | K::Door { .. } | K::Trapdoor { .. } | K::Gate { .. } | K::Note | K::Tnt | K::Rail { .. } | K::PlainRail | K::Hopper { .. } | K::Dispenser { .. } | K::CmdBlock | K::Bulb { .. } | K::Bell | K::Shelf { .. } | K::Skull | K::Dripleaf
        )
    }
    pub fn is_wire(self) -> bool {
        matches!(self, K::Wire { .. })
    }
}

/// 面の性質（ブロックごと）
pub const SOLID_ALL: u16 = 0x3f;
/// 信号を通す（固い不透明ブロック）
pub const CONDUCTOR: u16 = 1 << 6;
/// ピストンで押せない
pub const IMMOVABLE: u16 = 1 << 7;
/// ピストンで押すと壊れる
pub const BREAKS: u16 = 1 << 8;
/// ブロックエンティティを持つ（押さない）
pub const HAS_BE: u16 = 1 << 9;
/// 粘着（スライム・ハチミツ）
pub const SLIME: u16 = 1 << 10;
pub const HONEY: u16 = 1 << 11;
/// 中身の量をコンパレーターが読める
pub const MEASURABLE: u16 = 1 << 12;
/// 水・溶岩（押すと消える）
pub const LIQUID: u16 = 1 << 13;
/// 押せるが引けない（行動パックの minecraft:movable の push）
pub const NO_PULL: u16 = 1 << 14;
/// ジュークボックス（再生中だけまわりへ信号 15。blocks/jukebox.rs の playing）
pub const JUKEBOX: u16 = 1 << 15;

/// トリップワイヤーの糸とフック（engine/tripwire.rs）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trip {
    /// on = 踏まれている（powered_bit）・cut = ハサミの印（disarmed_bit）
    Wire { on: bool, cut: bool },
    /// dir = direction（0 南・1 西・2 北・3 東）・tied = つながっている（attached_bit）
    Hook { dir: u8, tied: bool, on: bool },
}

pub struct Table {
    pub air: u32,
    trips: HashMap<u32, Trip>,
    kinds: HashMap<u32, K>,
    flags: HashMap<u32, u16>,
    /// 線が向く（形がつながる）種類以外のブロック: ジュークボックス・トラップチェスト・避雷針・スカルクセンサー・立てた鐘（BDS 1.26.70.3 で測った）
    wire_link: std::collections::HashSet<u32>,
}

fn plate_kind(n: &str) -> Option<Plate> {
    if !n.ends_with("pressure_plate") {
        return None;
    }
    Some(match n {
        "light_weighted_pressure_plate" => Plate::Light,
        "heavy_weighted_pressure_plate" => Plate::Heavy,
        "stone_pressure_plate" | "polished_blackstone_pressure_plate" => Plate::Stone,
        _ => Plate::Wood,
    })
}

/// ピストンで押す・引くとどうなるかの実測（BDS 1.26.70.3）
fn measured_move(n: &str) -> Option<&'static str> {
    static T: std::sync::OnceLock<HashMap<&'static str, &'static str>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        include_str!("../../../data/vanilla/1.26.66/piston_move.tsv").lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')).collect()
    })
    .get(n)
    .copied()
}

/// 信号を通すか（BDS 1.26.70.3 で測った表。たいまつが付かず測れなかったものは表に無い）
fn measured_conductor(n: &str) -> Option<bool> {
    static T: std::sync::OnceLock<HashMap<&'static str, bool>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        include_str!("../../../data/vanilla/1.26.66/conductor.tsv").lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('\t')).map(|(a, b)| (a, b == "yes")).collect()
    })
    .get(n)
    .copied()
}

/// 押せないブロック（統合版）
fn immovable(n: &str) -> bool {
    matches!(
        n,
        "obsidian"
            | "crying_obsidian"
            | "bedrock"
            | "barrier"
            | "end_portal_frame"
            | "end_portal"
            | "end_gateway"
            | "portal"
            | "command_block"
            | "chain_command_block"
            | "repeating_command_block"
            | "structure_block"
            | "structure_void"
            | "jigsaw"
            | "respawn_anchor"
            | "reinforced_deepslate"
            | "border_block"
            | "allow"
            | "deny"
            | "light_block"
            | "moving_block"
            | "piston_arm_collision"
            | "sticky_piston_arm_collision"
            | "enchanting_table"
            | "ender_chest"
            | "beacon"
            | "jukebox"
            | "spawner"
            | "trial_spawner"
            | "vault"
            | "sculk_sensor"
            | "calibrated_sculk_sensor"
            | "sculk_catalyst"
            | "sculk_shrieker"
            | "lodestone"
            | "grindstone"
            | "mob_spawner"
            | "invisible_bedrock"
            | "glowingobsidian"
            | "client_request_placeholder_block"
    ) || n.starts_with("light_block")
}

/// ブロックエンティティを持つもの（ピストンで動かすときは中身ごと運ぶ）
pub fn has_be(n: &str) -> bool {
    crate::game::blocks::entity::be_id(n).is_some()
        || n.ends_with("shulker_box")
        || n.ends_with("_sign")
        || n.ends_with("_banner")
        || n.ends_with("_skull")
        || n.ends_with("_head")
        || matches!(
            n,
            "bed" | "flower_pot" | "jukebox" | "lectern" | "beehive" | "bee_nest" | "brewing_stand" | "cauldron" | "campfire" | "soul_campfire" | "decorated_pot" | "chiseled_bookshelf" | "frame" | "glow_frame" | "daylight_detector" | "daylight_detector_inverted" | "noteblock" | "crafter" | "creaking_heart" | "suspicious_sand" | "suspicious_gravel"
        )
}

/// 中身の量を読める
fn measurable(n: &str) -> bool {
    matches!(
        n,
        "creaking_heart" | "chest" | "trapped_chest" | "barrel" | "hopper" | "dispenser" | "dropper" | "furnace" | "lit_furnace" | "blast_furnace" | "lit_blast_furnace" | "smoker" | "lit_smoker" | "brewing_stand" | "cauldron" | "composter" | "cake" | "end_portal_frame" | "jukebox" | "respawn_anchor" | "beehive" | "bee_nest" | "lectern" | "chiseled_bookshelf" | "crafter" | "decorated_pot" | "frame" | "glow_frame"
    ) || n.ends_with("shulker_box")
        || n.ends_with("_shelf")
        || n.ends_with("copper_chest")
        || n.ends_with("candle_cake")
        || n.ends_with("copper_golem_statue")
        || n.ends_with("copper_bulb")
}

impl Table {
    pub fn build(blocks: &Blocks, tables: &Tables, air: u32) -> Table {
        let mut kinds = HashMap::new();
        let mut trips = HashMap::new();
        let mut flags = HashMap::new();
        let mut wire_link = std::collections::HashSet::new();
        for s in &blocks.states {
            let rid = s.network_hash;
            let n = s.name.strip_prefix("minecraft:").unwrap_or(&s.name);
            let gi = |k: &str| state::get_i(blocks, rid, k).unwrap_or(0);
            let gs = |k: &str| state::get_s(blocks, rid, k).unwrap_or("");
            let card = || face_of(gs("minecraft:cardinal_direction")).unwrap_or(2);
            let k = match n {
                "redstone_wire" => K::Wire { power: gi("redstone_signal").clamp(0, 15) as u8 },
                "redstone_torch" | "unlit_redstone_torch" => {
                    let att = match gs("torch_facing_direction") {
                        "top" | "unknown" | "" => 0,
                        o => face_of(o).unwrap_or(0),
                    };
                    K::Torch { lit: n == "redstone_torch", att }
                }
                "powered_repeater" | "unpowered_repeater" => K::Repeater { on: n == "powered_repeater", inp: card(), delay: gi("repeater_delay").clamp(0, 3) as u8 + 1 },
                "powered_comparator" | "unpowered_comparator" => K::Comparator { on: gi("output_lit_bit") != 0, inp: card(), sub: gi("output_subtract_bit") != 0 },
                "lever" => {
                    let v = gs("lever_direction");
                    let att = if v.starts_with("up") {
                        0
                    } else if v.starts_with("down") {
                        1
                    } else {
                        opp(face_of(v).unwrap_or(2))
                    };
                    K::Lever { on: gi("open_bit") != 0, att }
                }
                _ if n.ends_with("_button") => K::Button { on: gi("button_pressed_bit") != 0, att: opp(gi("facing_direction").clamp(0, 5) as u8), wood: !matches!(n, "stone_button" | "polished_blackstone_button") },
                "detector_rail" => K::PressurePlate { power: if gi("rail_data_bit") != 0 { 15 } else { 0 }, kind: Plate::Detector },
                _ if plate_kind(n).is_some() => K::PressurePlate { power: gi("redstone_signal").clamp(0, 15) as u8, kind: plate_kind(n).unwrap() },
                "redstone_block" => K::RsBlock,
                "observer" => K::Observer { face: face_of(gs("minecraft:facing_direction")).unwrap_or(0), on: gi("powered_bit") != 0 },
                "daylight_detector" | "daylight_detector_inverted" => K::Daylight { power: gi("redstone_signal").clamp(0, 15) as u8, inverted: n == "daylight_detector_inverted" },
                "tripwire_hook" => {
                    // direction: 0 南・1 西・2 北・3 東（引っかけの向き）。支えはその反対
                    let f = [3u8, 4, 2, 5][gi("direction").clamp(0, 3) as usize];
                    K::Hook { on: gi("powered_bit") != 0, att: opp(f) }
                }
                "target" => K::Target { power: 0 },
                // 避雷針: 雷が落ちたあと 8 tick 点く（mobs/lightning.rs）
                _ if n.ends_with("lightning_rod") => K::Lever { on: gi("powered_bit") != 0, att: opp(gi("facing_direction").clamp(0, 5) as u8) },
                "lectern" => K::Lectern { on: gi("powered_bit") != 0 },
                "sculk_sensor" | "calibrated_sculk_sensor" if gi("sculk_sensor_phase") == 1 => K::Sculk,
                "redstone_lamp" | "lit_redstone_lamp" => K::Lamp { lit: n == "lit_redstone_lamp" },
                "piston" | "sticky_piston" => K::Piston { sticky: n == "sticky_piston", face: piston_face(gi("facing_direction")) },
                "piston_arm_collision" | "sticky_piston_arm_collision" => K::PistonHead { sticky: n.starts_with("sticky"), face: piston_face(gi("facing_direction")) },
                "moving_block" => K::Moving,
                _ if (n.ends_with("_door") || n == "wooden_door") => K::Door { open: gi("open_bit") != 0, upper: gi("upper_block_bit") != 0 },
                _ if n.ends_with("trapdoor") => K::Trapdoor { open: gi("open_bit") != 0 },
                _ if n.ends_with("fence_gate") => K::Gate { open: gi("open_bit") != 0 },
                "noteblock" => K::Note,
                "tnt" => K::Tnt,
                "rail" => K::PlainRail,
                "golden_rail" | "activator_rail" => K::Rail { on: gi("rail_data_bit") != 0, activator: n == "activator_rail" },
                "hopper" => K::Hopper { locked: gi("toggle_bit") != 0 },
                "dispenser" | "dropper" | "crafter" => K::Dispenser { on: gi("triggered_bit") != 0, dropper: n == "dropper" },
                // ストラクチャーブロックも信号を受ける（structure_block.rs。口はコマンドブロックと同じ）
                "command_block" | "chain_command_block" | "repeating_command_block" | "structure_block" => K::CmdBlock,
                _ if n.ends_with("copper_bulb") => K::Bulb { lit: gi("lit") != 0, powered: gi("powered_bit") != 0 },
                _ if n.ends_with("_shelf") => K::Shelf { on: gi("powered_bit") != 0 },
                "bell" => K::Bell,
                "big_dripleaf" if gi("big_dripleaf_head") != 0 => K::Dripleaf,
                "dragon_head" | "piglin_head" => K::Skull,
                _ => K::Other,
            };
            if k != K::Other {
                kinds.insert(rid, k);
            }
            match n {
                "trip_wire" => drop(trips.insert(rid, Trip::Wire { on: gi("powered_bit") != 0, cut: gi("disarmed_bit") != 0 })),
                "tripwire_hook" => drop(trips.insert(rid, Trip::Hook { dir: gi("direction").clamp(0, 3) as u8, tied: gi("attached_bit") != 0, on: gi("powered_bit") != 0 })),
                _ => {}
            }
            // 面の性質
            let props = tables.blocks.get(&rid);
            let mut f: u16 = 0;
            if rid != air {
                match props {
                    Some(b) => {
                        for (i, s) in b.solid.iter().enumerate() {
                            if *s {
                                f |= 1 << i;
                            }
                        }
                        let opaque = b.diffuse.unwrap_or(15) == 15;
                        if f & SOLID_ALL == SOLID_ALL && opaque && !matches!(n, "redstone_block" | "observer" | "piston" | "sticky_piston" | "glowstone" | "tnt" | "slime" | "honey_block" | "sea_lantern" | "barrier" | "moving_block") && !n.ends_with("shulker_box") {
                            f |= CONDUCTOR;
                        }
                        // 固さが負（表に無いなど）は当てにならない（干し草・石英・ランプも負になっている）。押せないものは名前の表で決める
                        // 開いたフェンスゲートは当たり判定が無いが、押せる
                        if b.replaceable || (b.boxes.is_empty() && !matches!(n, "water" | "flowing_water" | "lava" | "flowing_lava" | "air") && !n.ends_with("fence_gate")) {
                            f |= BREAKS;
                        }
                    }
                    None => f |= SOLID_ALL | CONDUCTOR,
                }
            }
            // 測った表（BDS 1.26.70.3 で、横の線・下のたいまつで信号を入れ、付けたたいまつが消えるかを全ブロックで見た。tools/use-cmp/conduct.py）
            if let Some(c) = measured_conductor(n) {
                if c {
                    f |= CONDUCTOR;
                } else {
                    f &= !CONDUCTOR;
                }
            }
            // 行動パックのブロックの redstone_conductivity（書いてあればそれに従う）
            if s.name.contains(':') && !s.name.starts_with("minecraft:") {
                match crate::game::bp::block::get(&s.name).and_then(|x| x.conductor) {
                    Some(true) => f |= CONDUCTOR,
                    Some(false) => f &= !CONDUCTOR,
                    None => {}
                }
                // minecraft:movable（ピストン）
                use crate::game::bp::block::Movement as Mv;
                match crate::game::bp::block::get(&s.name).and_then(|x| x.movement) {
                    Some(Mv::Immovable) => f |= IMMOVABLE,
                    Some(Mv::Popped) => f |= BREAKS,
                    Some(Mv::Push) => f |= NO_PULL,
                    None => {}
                }
            }
            // 部品は信号を通さない（表に形の無い部品が「全面が固い」にならないように）
            if matches!(
                k,
                K::Wire { .. } | K::Torch { .. } | K::Repeater { .. } | K::Comparator { .. } | K::Lever { .. } | K::Button { .. } | K::PressurePlate { .. } | K::RsBlock | K::Observer { .. } | K::Daylight { .. } | K::Hook { .. } | K::PistonHead { .. } | K::Piston { .. } | K::Door { .. } | K::Trapdoor { .. } | K::Gate { .. } | K::Rail { .. } | K::PlainRail | K::Hopper { .. } | K::Bell | K::Moving
            ) {
                f &= !CONDUCTOR;
            }
            if immovable(n) {
                f |= IMMOVABLE;
            }
            if has_be(n) {
                f |= HAS_BE;
            }
            if matches!(n, "water" | "flowing_water" | "lava" | "flowing_lava") {
                f |= LIQUID | BREAKS;
            }
            // 押すと壊れる部品（統合版）
            // 12/8 BDS 1.26.66 で 1 つずつ押して確かめた: カボチャ・スイカ・葉・頭・飾り壺・焚き火・怪しい砂などは壊れる、
            // ランタン・粉雪は動く
            if matches!(n, "lantern" | "soul_lantern" | "powder_snow") {
                f &= !BREAKS;
            }
            if matches!(n, "redstone_wire" | "powered_repeater" | "unpowered_repeater" | "powered_comparator" | "unpowered_comparator" | "lever" | "redstone_torch" | "unlit_redstone_torch" | "torch" | "tripwire_hook" | "tripwire" | "ladder" | "vine" | "cocoa" | "cake" | "flower_pot" | "dragon_egg" | "scaffolding" | "pointed_dripstone" | "bamboo")
                || matches!(n, "pumpkin" | "carved_pumpkin" | "lit_pumpkin" | "melon_block" | "chorus_flower" | "chorus_plant" | "turtle_egg" | "sniffer_egg" | "decorated_pot" | "campfire" | "soul_campfire" | "suspicious_sand" | "suspicious_gravel" | "cactus" | "kelp" | "web")
                || n.ends_with("amethyst_cluster")
                || n.ends_with("amethyst_bud")
                || n.ends_with("leaves")
                || n.ends_with("_skull")
                || n.ends_with("_head")
                || n.ends_with("_button")
                || n.ends_with("pressure_plate")
                || n.ends_with("_door")
                || n == "wooden_door"
                || n.ends_with("carpet")
            {
                f |= BREAKS;
            }
            // ベッドは押すと壊れて 1 つ落ちる（BDS 1.26.70.3。足・頭のどちらを押しても。12/22 par-loot。1.26.66 では動かなかった）
            if n == "bed" || n.ends_with("_bed") {
                f &= !IMMOVABLE;
                f |= BREAKS;
            }
            // BDS 1.26.70.3 で 1 つずつ測った表（piston_move.tsv。上の決まりより先。水の入った物・測れなかった物は表に無い）
            match measured_move(n) {
                Some("move") => f &= !(BREAKS | IMMOVABLE | NO_PULL),
                Some("break") => f = (f & !(IMMOVABLE | NO_PULL)) | BREAKS,
                Some("fixed") => f = (f & !(BREAKS | NO_PULL)) | IMMOVABLE,
                Some("nopull") => f = (f & !(BREAKS | IMMOVABLE)) | NO_PULL,
                _ => {}
            }
            if n == "slime" {
                f |= SLIME;
            }
            if n == "honey_block" {
                f |= HONEY;
            }
            if measurable(n) {
                f |= MEASURABLE;
            }
            if n == "jukebox" {
                f |= JUKEBOX;
            }
            // 避雷針は錆びた物・ろうを塗った物も（どれも同じ部品。前は錆びていない 1 種だけで、錆びると線が離れた）
            if matches!(n, "jukebox" | "trapped_chest" | "sculk_sensor" | "calibrated_sculk_sensor") || n.ends_with("lightning_rod") || (n == "bell" && gs("attachment") == "standing") {
                wire_link.insert(rid);
            }
            if f != 0 {
                flags.insert(rid, f);
            }
        }
        Table { air, trips, kinds, flags, wire_link }
    }

    #[inline]
    pub fn kind(&self, rid: u32) -> K {
        self.kinds.get(&rid).copied().unwrap_or(K::Other)
    }
    #[inline]
    pub fn trip(&self, rid: u32) -> Option<Trip> {
        self.trips.get(&rid).copied()
    }
    /// 線が向くブロック（種類で決まらない分）
    #[inline]
    pub fn wire_link(&self, rid: u32) -> bool {
        self.wire_link.contains(&rid)
    }
    #[inline]
    pub fn flags(&self, rid: u32) -> u16 {
        self.flags.get(&rid).copied().unwrap_or(0)
    }
    #[inline]
    pub fn conductor(&self, rid: u32) -> bool {
        self.flags(rid) & CONDUCTOR != 0
    }
    #[inline]
    pub fn face_solid(&self, rid: u32, f: u8) -> bool {
        self.flags(rid) & (1 << f) != 0
    }
    #[inline]
    pub fn full_solid(&self, rid: u32) -> bool {
        self.flags(rid) & SOLID_ALL == SOLID_ALL
    }
    /// レッドストーンに関わるブロックの状態（チャンクに入っているか見る・置かれたら知る）
    pub fn relevant_rids(&self) -> impl Iterator<Item = u32> + '_ {
        self.kinds.iter().filter(|(_, k)| !matches!(k, K::Door { .. } | K::Trapdoor { .. } | K::Gate { .. } | K::Bell | K::Moving)).map(|(r, _)| *r)
    }
}

/// ピストンの facing_direction → 押す向きの面
pub fn piston_face(v: i32) -> u8 {
    match v {
        0 => 0,
        1 => 1,
        2 => 3,
        3 => 2,
        4 => 5,
        5 => 4,
        _ => 1,
    }
}

/// 押す向きの面 → ピストンの facing_direction
pub fn piston_state(face: u8) -> i32 {
    match face {
        0 => 0,
        1 => 1,
        3 => 2,
        2 => 3,
        5 => 4,
        4 => 5,
        _ => 1,
    }
}
