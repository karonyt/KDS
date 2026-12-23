//! 魚・ウーパールーパー・オタマジャクシをバケツですくう／バケツから出す。
//!
//! BDS 1.26.70.3 で測った（tools/use-cmp/mobuse.py と 12/10 の記録）:
//! - 水入りバケツで触ると `<種類>_bucket` になる。モブの記録（保存と同じ NBT）がアイテムの tag に入り、モブは消える。
//!   音は bucket.fill.fish（モブのいたブロックの角・だれの音でもない）。
//! - 熱帯魚とウーパールーパーは、名前の後ろに付く呼び名（BodyID・ColorID・Color2ID と AppendCustomName）も tag に入る。
//! - 置くと水のブロックとモブ（ブロックの底の真ん中）が出る。音は spawn と、使った人の足元の bucket.empty.fish。

use super::{mob_sound, send_to};
use crate::game::entities::Entities;
use crate::game::items::Stack;
use crate::game::players::Outbox;
use crate::game::session::{Session, Shared};
use crate::nethernet::server::ConnId;
use crate::proto::nbt::{Compound, Value};
use std::collections::HashMap;

const KINDS: [(&str, &str); 6] = [
    ("minecraft:cod", "cod_bucket"),
    ("minecraft:salmon", "salmon_bucket"),
    ("minecraft:pufferfish", "pufferfish_bucket"),
    ("minecraft:tropicalfish", "tropical_fish_bucket"),
    ("minecraft:axolotl", "axolotl_bucket"),
    ("minecraft:tadpole", "tadpole_bucket"),
];

/// モブ → 入れるバケツ（minecraft: なし）
pub fn bucket_of(mob: &str) -> Option<&'static str> {
    KINDS.iter().find(|k| k.0 == mob).map(|k| k.1)
}

/// バケツ（minecraft: なし）→ 中のモブ
pub fn mob_of(item: &str) -> Option<&'static str> {
    KINDS.iter().find(|k| k.1 == item).map(|k| k.0)
}

const FISH_COLOURS: [&str; 16] = ["White", "Orange", "Magenta", "Sky", "Yellow", "Lime", "Rose", "Gray", "Silver", "Teal", "Plum", "Blue", "Brown", "Green", "Red", "Black"];
/// 熱帯魚の形（Variant 0・1）× 模様（MarkVariant 0〜5）
const FISH_BODIES: [[&str; 6]; 2] = [["Kob", "Sunstreak", "Snooper", "Dasher", "Brinely", "Spotty"], ["Flopper", "Stripey", "Glitter", "Blockfish", "Betty", "Clayfish"]];
const AXOLOTL_COLOURS: [&str; 5] = ["Lucy", "Cyan", "Gold", "Wild", "Blue"];

/// 名前の後ろに付く呼び名（熱帯魚・ウーパールーパー）
fn display(c: &mut Compound, id: &str, variant: i32, mark: i32, color: i32, color2: i32, baby: bool) {
    match id {
        "minecraft:tropicalfish" => {
            let body = FISH_BODIES[(variant.clamp(0, 1)) as usize][(mark.clamp(0, 5)) as usize];
            let many = if color == color2 { "Single" } else { "Multi" };
            c.insert("AppendCustomName", Value::Byte(1));
            c.insert("BodyID", Value::String(format!("item.tropicalBody{body}{many}.name")));
            c.insert("ColorID", Value::String(format!("item.tropicalColor{}.name", FISH_COLOURS[(color & 15) as usize])));
            if color != color2 {
                c.insert("Color2ID", Value::String(format!("item.tropicalColor{}.name", FISH_COLOURS[(color2 & 15) as usize])));
            }
        }
        "minecraft:axolotl" => {
            c.insert("AppendCustomName", Value::Byte(1));
            c.insert("BodyID", Value::String(format!("item.axolotl{}BodySingle.name", if baby { "Baby" } else { "Adult" })));
            c.insert("ColorID", Value::String(format!("item.axolotlColor{}.name", AXOLOTL_COLOURS[(variant.clamp(0, 4)) as usize])));
        }
        _ => {}
    }
}

/// 空のバケツですくうモブ（水を使わない）→ 入れるバケツ。BDS 1.26.70.3 で測った（12/21）:
/// 大人の硫黄キューブ（Size 2）だけ。小さい硫黄キューブには何も起きない。音は bucket.fill.land_animal（モブのいたブロックの角）、
/// アイテムの tag はモブの記録（Size・Variant・Mainhand の吸い込んだブロック・性質など）。
const DRY: [(&str, &str); 1] = [("minecraft:sulfur_cube", "sulfur_cube_bucket")];

/// 空のバケツで入れるバケツ（minecraft: なし）
pub fn dry_bucket_of(mob: &str) -> Option<&'static str> {
    DRY.iter().find(|k| k.0 == mob).map(|k| k.1)
}

/// 空のバケツで出すバケツ（minecraft: なし）→ 中のモブ
pub fn dry_mob_of(item: &str) -> Option<&'static str> {
    DRY.iter().find(|k| k.1 == item).map(|k| k.0)
}

/// 水入りバケツでモブをすくう。すくえたら true（手の物は入れ替え済み）。
pub fn catch(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    catch_with(ents, sessions, shared, id, target, out, false)
}

/// 空のバケツでモブ（大人の硫黄キューブ）をすくう。すくえたら true（手の物は入れ替え済み）。
pub fn catch_dry(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox) -> bool {
    catch_with(ents, sessions, shared, id, target, out, true)
}

fn catch_with(ents: &mut Entities, sessions: &mut HashMap<ConnId, Session>, shared: &Shared, id: ConnId, target: u64, out: &mut Outbox, dry: bool) -> bool {
    let Some(m) = ents.mobs.list.get(&target) else { return false };
    if m.dead.is_some() {
        return false;
    }
    let d = m.def();
    let item = if dry {
        if m.is_baby() {
            return false;
        }
        dry_bucket_of(&d.id)
    } else {
        bucket_of(&d.id)
    };
    let Some(item) = item else { return false };
    let Some(info) = shared.tables.by_name(&format!("minecraft:{item}")) else { return false };
    let tags = shared.ws.entity_tags.lock().unwrap().get(&target).cloned().unwrap_or_default();
    let mut c = super::mob_nbt(m, &tags, Some(shared), &HashMap::new(), &[]);
    display(&mut c, &d.id, m.variant, m.mark, m.color, m.color2, m.is_baby());
    let at = [m.pos[0].floor(), m.pos[1].floor(), m.pos[2].floor()];
    let snd = mob_sound(if dry { "bucket.fill.land_animal" } else { "bucket.fill.fish" }, at, "");
    let mut to: Vec<ConnId> = m.viewers.iter().copied().collect();
    if !to.contains(&id) {
        to.push(id);
    }
    for v in to {
        out.push(v, snd.clone());
    }
    ents.mobs.stow(shared, target, out); // バケツの記録に書いた（倒れてはいない）
    let st = Stack { id: info.id, meta: 0, count: 1, block_rid: 0, nbt: Some(c), stack_id: 0 };
    super::life::use_held(sessions, shared, id, Some(st), out);
    true
}

/// 空のバケツで出すモブ（硫黄キューブ）を at の床の真ん中に出す。tag に記録があればそのモブ（大きさ・吸い込んだブロックも戻る）、無ければ新しく。
/// 出た音は鳴らさない（BDS 1.26.70.3。使った人の bucket.empty.land_animal は呼ぶ側）
pub fn release_dry(ents: &mut Entities, shared: &Shared, item: &str, tag: Option<&Compound>, at: [i32; 3]) {
    let Some(mob) = dry_mob_of(item) else { return };
    let Some(def) = super::tables().find(mob) else { return };
    let pos = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
    let rid = match tag.filter(|c| c.str("identifier") == Some(mob)) {
        Some(c) => ents.mobs.restore_one(shared, def, c, pos),
        None => ents.mobs.spawn_ex(shared, def, pos, 0.0, true, Some("minecraft:entity_spawned")),
    };
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        m.pos = pos;
        m.persistent = true;
    }
}

/// バケツを空けた所（水はもう置いてある）へ中のモブを出す。tag に記録があればそのモブ、無ければ新しく。
pub fn release(ents: &mut Entities, sessions: &HashMap<ConnId, Session>, shared: &Shared, out: &mut Outbox, item: &str, tag: Option<&Compound>, at: [i32; 3]) {
    let Some(mob) = mob_of(item) else { return };
    let Some(def) = super::tables().find(mob) else { return };
    let pos = [at[0] as f32 + 0.5, at[1] as f32, at[2] as f32 + 0.5];
    let saved = tag.filter(|c| c.str("identifier") == Some(mob));
    let rid = match saved {
        Some(c) => ents.mobs.restore_one(shared, def, c, pos),
        None => ents.mobs.spawn_ex(shared, def, pos, 0.0, true, Some("minecraft:entity_spawned")),
    };
    if let Some(m) = ents.mobs.list.get_mut(&rid) {
        m.pos = pos;
        m.persistent = true;
        // 出てきた音は、新しく出たときだけ（すくったモブを戻したときは鳴らない）
        if saved.is_none() {
            let snd = mob_sound("spawn", [pos[0], pos[1] + m.def().height * 0.85, pos[2]], mob);
            let near: Vec<ConnId> = sessions.iter().filter(|(_, s)| s.wants_chunk(at[0] >> 4, at[2] >> 4)).map(|(c, _)| *c).collect();
            send_to(out, &near.into_iter().collect(), &snd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(bucket_of("minecraft:tropicalfish"), Some("tropical_fish_bucket"));
        assert_eq!(mob_of("axolotl_bucket"), Some("minecraft:axolotl"));
        assert_eq!(mob_of("water_bucket"), None);
        // 硫黄キューブは空のバケツで（水入りの表には無い。置いても水は出ない）
        assert_eq!(dry_bucket_of("minecraft:sulfur_cube"), Some("sulfur_cube_bucket"));
        assert_eq!(dry_mob_of("sulfur_cube_bucket"), Some("minecraft:sulfur_cube"));
        assert_eq!(bucket_of("minecraft:sulfur_cube"), None);
        assert_eq!(mob_of("sulfur_cube_bucket"), None);
        // BDS: Color 7・Color2 2 の Kob → item.tropicalBodyKobMulti.name・Gray・Magenta
        let mut c = Compound::default();
        display(&mut c, "minecraft:tropicalfish", 0, 0, 7, 2, false);
        assert_eq!(c.str("BodyID"), Some("item.tropicalBodyKobMulti.name"));
        assert_eq!(c.str("ColorID"), Some("item.tropicalColorGray.name"));
        assert_eq!(c.str("Color2ID"), Some("item.tropicalColorMagenta.name"));
        let mut c = Compound::default();
        display(&mut c, "minecraft:axolotl", 0, 0, 0, 0, false);
        assert_eq!(c.str("BodyID"), Some("item.axolotlAdultBodySingle.name"));
        assert_eq!(c.str("ColorID"), Some("item.axolotlColorLucy.name"));
    }
}
