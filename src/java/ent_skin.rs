//! 人の形の独自エンティティ（統合版の geometry.humanoid.custom を借りて絵だけ持つもの: Earth のディーラー・ゆうた・ダンジョンの NPC・タイタン）を、
//! Java の mannequin に Java 用リソースパックの肌の絵を着せて見せる（ents.rs から。パックを読み込めた人だけ。無いと絵が欠けて紫黒になる）。
//!
//! 表は data/java/entity-skins.tsv（tools/java-rp/humanoid.py が作る: 統合版の名前・肌の絵（query.variant の順）・slim）。
//! entity data の profile（26.3 の EntityDataSerializers.RESOLVABLE_PROFILE = 41。jar の ResolvableProfile.STREAM_CODEC）:
//!   Either<GameProfile, Partial> の bool（false = Partial）・Partial{ 名前 Optional<String>・UUID Optional<UUID>・properties（varint 数）}
//!   ・PlayerSkin.Patch{ body Optional<Identifier>・cape・elytra Optional<Identifier>・model Optional<bool（true = slim）> }

use super::meta::Meta;
use std::collections::HashMap;
use std::sync::OnceLock;

const RESOLVABLE_PROFILE: i32 = 41;

/// 表を先に読む（mod.rs の warmer）
pub(crate) fn warm() {
    let _ = table();
}

fn table() -> &'static HashMap<String, (Vec<String>, bool)> {
    static T: OnceLock<HashMap<String, (Vec<String>, bool)>> = OnceLock::new();
    T.get_or_init(|| {
        let side = super::rpack::side_table("entity-skins.tsv");
        include_str!("../../data/java/entity-skins.tsv")
            .lines()
            .chain(side.lines())
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let texs: Vec<String> = f.get(1)?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                Some((f.first()?.trim().to_string(), (texs, f.get(2).is_some_and(|x| x.trim() == "1"))))
            })
            .collect()
    })
}

/// 表にある独自エンティティなら mannequin の profile に肌を付ける
pub(crate) fn apply(m: &mut Meta, java: &str, id: &str, variant: i32) {
    if java != "mannequin" {
        return;
    }
    let Some((texs, slim)) = table().get(id) else { return };
    let Some(tex) = texs.get(variant.max(0) as usize).or_else(|| texs.first()) else { return };
    m.raw("profile", RESOLVABLE_PROFILE, |w| {
        // Partial（名前・UUID なし・properties 0）
        w.bool(false).bool(false).bool(false).varint(0);
        // PlayerSkin.Patch: body・cape なし・elytra なし・model
        w.bool(true).string(tex).bool(false).bool(false).bool(true).bool(*slim);
    });
}
