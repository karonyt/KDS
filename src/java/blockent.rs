//! ブロックエンティティ（いまは看板・吊り看板）を Java の形に。
//! 統合版の NBT（FrontText/BackText の Text・SignTextColor・IgnoreLighting、IsWaxed）から作る。

use crate::proto::nbt::Compound;

use super::codec::Nbt;

/// block_entity_type の番号（26.3 の jar の BlockEntityTypes の登録順: furnace 0・chest 1・…・sign 7・hanging_sign 8）
pub const SIGN: i32 = 7;
pub const HANGING_SIGN: i32 = 8;
/// mob_spawner（hanging_sign の次）
pub const MOB_SPAWNER: i32 = 9;

/// 染料の色（Java の名前と統合版の看板の色 ARGB）
const DYES: [(&str, u32); 16] = [
    ("white", 0xFFF0F0F0),
    ("orange", 0xFFF9801D),
    ("magenta", 0xFFC74EBD),
    ("light_blue", 0xFF3AB3DA),
    ("yellow", 0xFFFED83D),
    ("lime", 0xFF80C71F),
    ("pink", 0xFFF38BAA),
    ("gray", 0xFF474F52),
    ("light_gray", 0xFF9D9D97),
    ("cyan", 0xFF169C9C),
    ("purple", 0xFF8932B8),
    ("blue", 0xFF3C44AA),
    ("brown", 0xFF835432),
    ("green", 0xFF5E7C16),
    ("red", 0xFFB02E26),
    ("black", 0xFF000000),
];

fn dye(argb: i64) -> &'static str {
    let c = argb as u32;
    let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
    let mut best = ("black", u32::MAX);
    for (n, d) in DYES {
        let (dr, dg, db) = ((d >> 16) & 255, (d >> 8) & 255, d & 255);
        let e = r.abs_diff(dr).pow(2) + g.abs_diff(dg).pow(2) + b.abs_diff(db).pow(2);
        if e < best.1 {
            best = (n, e);
        }
    }
    best.0
}

fn side(be: &Compound, k: &str) -> Nbt {
    let t = be.compound(k);
    let text = t.and_then(|t| t.str("Text")).unwrap_or("");
    let mut lines: Vec<Nbt> = text.split('\n').take(4).map(|l| Nbt::Str(l.chars().take(90).collect())).collect();
    while lines.len() < 4 {
        lines.push(Nbt::Str(String::new()));
    }
    let color = t.and_then(|t| t.int("SignTextColor")).map(dye).unwrap_or("black");
    let glow = t.and_then(|t| t.int("IgnoreLighting")).unwrap_or(0) != 0;
    Nbt::Compound(vec![("messages".into(), Nbt::List(lines)), ("color".into(), Nbt::Str(color.into())), ("has_glowing_text".into(), Nbt::Byte(glow as i8))])
}

/// 統合版のブロックエンティティ → (Java の種類, NBT)。看板以外は None
pub fn java(be: &Compound) -> Option<(i32, Nbt)> {
    let ty = match be.str("id")? {
        "Sign" => SIGN,
        "HangingSign" => HANGING_SIGN,
        "MobSpawner" => return spawner(be),
        "CommandBlock" => return super::cmdblock::java(be),
        "StructureBlock" => return super::structblock::java(be),
        _ => return None,
    };
    let waxed = be.int("IsWaxed").unwrap_or(0) != 0;
    Some((ty, Nbt::Compound(vec![("front_text".into(), side(be, "FrontText")), ("back_text".into(), side(be, "BackText")), ("is_waxed".into(), Nbt::Byte(waxed as i8))])))
}

/// 統合版のモブの名前 → Java の名前（entities.tsv の 2 列目 → 1 列目。同じ名前があればそれ、無ければ最初に当たったもの）
pub(super) fn java_mob(bedrock: &str) -> String {
    static T: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m = std::collections::HashMap::new();
        for l in include_str!("../../data/java/26.3/entities.tsv").lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() > 2 {
                // 同じ名前の行を先に（zombie と giant はどちらも統合版の zombie）
                let j = format!("minecraft:{}", f[1]);
                if j == f[2] {
                    m.insert(f[2].to_string(), j);
                } else {
                    m.entry(f[2].to_string()).or_insert(j);
                }
            }
        }
        m
    });
    t.get(bedrock).cloned().unwrap_or_else(|| bedrock.to_string())
}

/// モンスタースポナー: 中のモブ（SpawnData.entity.id）だけあれば Java のクライアントが回して描く
fn spawner(be: &Compound) -> Option<(i32, Nbt)> {
    let mob = be.str("EntityIdentifier").unwrap_or("");
    let mut v = vec![];
    if !mob.is_empty() {
        let ent = Nbt::Compound(vec![("id".into(), Nbt::Str(java_mob(mob)))]);
        v.push(("SpawnData".into(), Nbt::Compound(vec![("entity".into(), ent)])));
    }
    Some((MOB_SPAWNER, Nbt::Compound(v)))
}
