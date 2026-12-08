//! NPC（minecraft:npc）と /dialogue（12/7）。
//!
//! BDS 1.26.66 で撮ったもの:
//! - /summon npc → AddActor minecraft:npc。名前（4）"NPC"、40（NPC_DATA・文字列）に npc.json の npc_data（skin_list）を入れる。
//! - npc.json: 当たり 0.6×2.1・look_at_player 6・damage_sensor all no（傷つかない）・fire_immune・nameable（名札で変えられない）。
//!   minecraft:health が無いので mobs.json から落ちる。ここで表を作る（防具立てを写し、考えは Still＝見るだけ）。
//! - /dialogue open <npc> <player> → NPCDialogue {EntityUniqueID: NPC の unique id（u64）, ActionType 0, 残りは空} と
//!   commands.dialogue.success [人の名前]。NPC でない → noNpcComponent。知らない scene → invalidScene（open・change とも）。
//!   karo は会話の場面（行動パックの dialogue/）を読まないので、scene を指定すると invalidScene になる。

use super::defs::{Brain, MobDef};

pub const ID: &str = "minecraft:npc";

/// BDS の AddActor の 40 そのまま（npc.json の npc_data を BDS が書き直した形）
pub const NPC_DATA: &str = r#"{"picker_offsets":{"scale":[1.70,1.70,1.70],"translate":[0,20,0]},"portrait_offsets":{"scale":[1.750,1.750,1.750],"translate":[-7,50,0]},"skin_list":[{"variant":0},{"variant":1},{"variant":2},{"variant":3},{"variant":4},{"variant":5},{"variant":6},{"variant":7},{"variant":8},{"variant":9},{"variant":10},{"variant":11},{"variant":12},{"variant":13},{"variant":14},{"variant":15},{"variant":16},{"variant":17},{"variant":18},{"variant":19},{"variant":25},{"variant":26},{"variant":27},{"variant":28},{"variant":29},{"variant":30},{"variant":31},{"variant":32},{"variant":33},{"variant":34},{"variant":20},{"variant":21},{"variant":22},{"variant":23},{"variant":24},{"variant":35},{"variant":36},{"variant":37},{"variant":38},{"variant":39},{"variant":40},{"variant":41},{"variant":42},{"variant":43},{"variant":44},{"variant":50},{"variant":51},{"variant":52},{"variant":53},{"variant":54},{"variant":45},{"variant":46},{"variant":47},{"variant":48},{"variant":49},{"variant":55},{"variant":56},{"variant":57},{"variant":58},{"variant":59}]}"#;

/// 表（防具立てを写す）
pub fn def(base: &MobDef) -> MobDef {
    let mut d = base.clone();
    d.id = ID.to_string();
    d.category = "creature".into();
    d.summonable = true;
    d.brain = Brain::Still;
    d.look = true;
    d.width = 0.6;
    d.height = 2.1;
    d.health = 20.0;
    d.init_health = 20.0;
    d.speed = 0.0;
    d.fire_immune = true;
    d.gravity = true;
    d.collide = true;
    d.loot = None;
    d.families = vec![];
    d
}

/// NPCDialogue（169）: unique id（u64 LE）・action（varint。0 開く・1 閉じる）・dialogue・scene・名前・action json
pub fn dialogue_pk(unique: i64, action: i32) -> Vec<u8> {
    crate::proto::packets::packet(169, |w| {
        w.u64(unique as u64).vari32(action).string("").string("").string("").string("");
    })
}
