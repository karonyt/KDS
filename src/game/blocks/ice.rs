//! 氷・薄氷をプレイヤーが壊したときに水が残る（12/20 かろん「氷が水にならない」）。
//!
//! 仕様（minecraft.wiki の Ice「Creating water」・Frosted Ice「Breaking」。2026-12-20 に読んだ）:
//! - 氷: シルクタッチなしで掘ると、真下が動きを止めるブロック（当たりの箱がある物）か液体なら、水源になる。
//!   真下が空気などなら何も残らない。シルクタッチなら氷が落ちて水は残らない。
//! - 薄氷: シルクタッチでも何も落ちず、ほかの壊し方と同じく水が残る（条件は氷と同じ）。
//! - ネザーでは水にならない（煙も出ない）。
//! - 水になるのは「プレイヤーが掘った」ときだけ（Java の IceBlock.playerDestroy）。クリエイティブ・爆発・コマンドでは水にならない。
//!   ※ クリエイティブで水にならないことは BDS では確かめていない（Java と同じとした）。
//! 明るさで溶ける方は ticking/nature.rs の ice_random。

use crate::game::session::Shared;

/// 掘ったあとに残すブロック（水源）。残さないなら None。
/// `below` は真下の (1 層目, 2 層目)。`dim` は 0 地上・1 ネザー・2 エンド。
pub fn water_left(sh: &Shared, old: u32, below: (u32, u32), silk: bool, survival: bool, dim: i32) -> Option<u32> {
    let name = sh.blocks.by_hash(old).map(|b| b.name.as_str())?;
    let frosted = match name {
        "minecraft:ice" => false,
        "minecraft:frosted_ice" => true,
        _ => return None,
    };
    if !survival || dim == 1 || (silk && !frosted) {
        return None;
    }
    if !supports(sh, below) {
        return None;
    }
    crate::game::blocks::state::of(&sh.blocks, "minecraft:water", &[("liquid_depth", crate::game::blocks::state::V::I(0))])
}

/// 真下が動きを止めるブロックか液体か
fn supports(sh: &Shared, (a, b): (u32, u32)) -> bool {
    is_liquid(sh, a) || is_liquid(sh, b) || (a != sh.air && sh.tables.blocks.get(&a).is_none_or(|t| !t.boxes.is_empty()))
}

fn is_liquid(sh: &Shared, r: u32) -> bool {
    matches!(sh.blocks.by_hash(r).map(|b| b.name.as_str()), Some("minecraft:water" | "minecraft:flowing_water" | "minecraft:lava" | "minecraft:flowing_lava"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::blocks::state;

    fn shared() -> Shared {
        let _ = crate::data::vanilla();
        let cfg = crate::config::Config::load(std::path::Path::new("")).unwrap();
        Shared::new(None, cfg)
    }

    #[test]
    fn ice_leaves_water_like_wiki() {
        let sh = shared();
        let b = |n: &str| state::of(&sh.blocks, n, &[]).unwrap();
        let ice = b("minecraft:ice");
        let frosted = state::of(&sh.blocks, "minecraft:frosted_ice", &[("age", state::V::I(0))]).unwrap();
        let water = state::of(&sh.blocks, "minecraft:water", &[("liquid_depth", state::V::I(0))]).unwrap();
        let stone = b("minecraft:stone");
        let packed = b("minecraft:packed_ice");
        let torch = b("minecraft:torch");
        let air = sh.air;
        // 真下が石・水・ほかの氷 → 水源
        assert_eq!(water_left(&sh, ice, (stone, air), false, true, 0), Some(water));
        assert_eq!(water_left(&sh, ice, (water, air), false, true, 0), Some(water));
        assert_eq!(water_left(&sh, ice, (ice, air), false, true, 2), Some(water));
        // 真下が空気・当たりの無いたいまつ → 残らない
        assert_eq!(water_left(&sh, ice, (air, air), false, true, 0), None);
        assert_eq!(water_left(&sh, ice, (torch, air), false, true, 0), None);
        // シルクタッチ・クリエイティブ・ネザー → 残らない
        assert_eq!(water_left(&sh, ice, (stone, air), true, true, 0), None);
        assert_eq!(water_left(&sh, ice, (stone, air), false, false, 0), None);
        assert_eq!(water_left(&sh, ice, (stone, air), false, true, 1), None);
        // 薄氷はシルクタッチでも水
        assert_eq!(water_left(&sh, frosted, (stone, air), true, true, 0), Some(water));
        // 氷塊は水にならない
        assert_eq!(water_left(&sh, packed, (stone, air), false, true, 0), None);
    }
}
