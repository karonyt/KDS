#!/usr/bin/env python3
"""バイオームの表（data/vanilla/<版>/biomes.json）を BDS の behavior_packs/vanilla*/biomes/*.biome.json から作る。

中身: {"<名前>": [番号, [タグ...]]}。番号は Bedrock の固定の値（チャンクの Data3D に入る数。dragonfly の biome 表と同じ）。
サーバーは自然湧き（mobs/spawn.rs）でバイオームのタグを見る。

使い方: tools/biomes-from-bp.py <bp の biomes フォルダ> <出力>
"""
import json, os, sys

IDS = {
    "ocean": 0, "plains": 1, "desert": 2, "extreme_hills": 3, "forest": 4, "taiga": 5, "swampland": 6, "river": 7,
    "hell": 8, "the_end": 9, "legacy_frozen_ocean": 10, "frozen_river": 11, "ice_plains": 12, "ice_mountains": 13,
    "mushroom_island": 14, "mushroom_island_shore": 15, "beach": 16, "desert_hills": 17, "forest_hills": 18,
    "taiga_hills": 19, "extreme_hills_edge": 20, "jungle": 21, "jungle_hills": 22, "jungle_edge": 23, "deep_ocean": 24,
    "stone_beach": 25, "cold_beach": 26, "birch_forest": 27, "birch_forest_hills": 28, "roofed_forest": 29,
    "cold_taiga": 30, "cold_taiga_hills": 31, "mega_taiga": 32, "mega_taiga_hills": 33, "extreme_hills_plus_trees": 34,
    "savanna": 35, "savanna_plateau": 36, "mesa": 37, "mesa_plateau_stone": 38, "mesa_plateau": 39, "warm_ocean": 40,
    "deep_warm_ocean": 41, "lukewarm_ocean": 42, "deep_lukewarm_ocean": 43, "cold_ocean": 44, "deep_cold_ocean": 45,
    "frozen_ocean": 46, "deep_frozen_ocean": 47, "bamboo_jungle": 48, "bamboo_jungle_hills": 49,
    "sunflower_plains": 129, "desert_mutated": 130, "extreme_hills_mutated": 131, "flower_forest": 132,
    "taiga_mutated": 133, "swampland_mutated": 134, "ice_plains_spikes": 140, "jungle_mutated": 149,
    "jungle_edge_mutated": 151, "birch_forest_mutated": 155, "birch_forest_hills_mutated": 156,
    "roofed_forest_mutated": 157, "cold_taiga_mutated": 158, "redwood_taiga_mutated": 160,
    "redwood_taiga_hills_mutated": 161, "extreme_hills_plus_trees_mutated": 162, "savanna_mutated": 163,
    "savanna_plateau_mutated": 164, "mesa_bryce": 165, "mesa_plateau_stone_mutated": 166, "mesa_plateau_mutated": 167,
    "soulsand_valley": 178, "crimson_forest": 179, "warped_forest": 180, "basalt_deltas": 181, "jagged_peaks": 182,
    "frozen_peaks": 183, "snowy_slopes": 184, "grove": 185, "meadow": 186, "lush_caves": 187, "dripstone_caves": 188,
    "stony_peaks": 189, "deep_dark": 190, "mangrove_swamp": 191, "cherry_grove": 192, "pale_garden": 193,
    # BDS 1.26.70.3 で /locate biome の場所へ行き、保存された Data3D から読んだ番号（2026-12-09）
    "sulfur_caves": 194, "dappled_forest": 195, "ice_caves": 196,
}

src, dst = sys.argv[1], sys.argv[2]
out = {}
for f in sorted(os.listdir(src)):
    if not f.endswith(".json"):
        continue
    j = json.load(open(os.path.join(src, f)))
    b = j["minecraft:biome"]
    name = b["description"]["identifier"].removeprefix("minecraft:")
    tags = b.get("components", {}).get("minecraft:tags", {}).get("tags", [])
    if name not in IDS:
        print("番号の分からないバイオーム:", name, file=sys.stderr)
        continue
    out[name] = [IDS[name], tags]
missing = sorted(set(IDS) - set(out))
if missing:
    print("BP に無いバイオーム:", missing, file=sys.stderr)
json.dump(out, open(dst, "w"), ensure_ascii=False, separators=(",", ":"), sort_keys=True)
print(f"バイオーム {len(out)}")
