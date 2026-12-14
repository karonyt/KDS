/// 6 面とも固いが BDS 1.26.70.3 でシュルカーがくっつかなかったブロック（12/14 測った。1 つずつ置いて上に summon し、
/// すぐテレポートしたもの。2 回ずつ試して揃ったもの）。ガラス（色付き・強化・遮光も）はこの外で名前で見る。
/// くっついた: 石・土・原木・羊毛・樽・スライム・オブザーバー・粘着ピストン・バリア・レッドストーンランプ・スポナー・
/// コマンドブロック・ターゲット・カボチャ・岩盤・氷塊（packed_ice）・青氷（1 回は離れた）
const NOT_ATTACH: &[&str] = &[
    "azalea",
    "beacon",
    "brittle_ice",
    "copper_golem_statue",
    "dragon_egg",
    "exposed_copper_golem_statue",
    "flowering_azalea",
    "frosted_ice",
    "glowstone",
    "honey_block",
    "ice",
    "jigsaw",
    "oxidized_copper_golem_statue",
    "piston",
    "portal",
    "sea_lantern",
    "structure_block",
    "tnt",
    "underwater_tnt",
    "waxed_copper_golem_statue",
    "waxed_exposed_copper_golem_statue",
    "waxed_oxidized_copper_golem_statue",
    "waxed_weathered_copper_golem_statue",
    "weathered_copper_golem_statue",
];
