#!/usr/bin/env python3
# 使い方: gen.py <ツール群: hand|shears|silk|all> [開始番号] — 素手・ハサミ・シルクタッチで実際に壊して落とし物を比べる（!break）
import sys
def two(n, st="upper_block_bit"):
    return [(0, f'{n} ["{st}"=false]'), (1, f'{n} ["{st}"=true]')]
LEAVES = ["oak_leaves", "spruce_leaves", "birch_leaves", "jungle_leaves", "acacia_leaves", "dark_oak_leaves", "azalea_leaves", "azalea_leaves_flowered", "mangrove_leaves", "cherry_leaves", "pale_oak_leaves"]
# (ラベル, [(dy, 置く文字列)], 壊す dy, ハサミの対象か, シルクの道具)
B = []
def one(n, shears=False, silk="pickaxe", s=None):
    B.append((n, [(0, s or n)], 0, shears, silk))
for n in ["tall_grass", "large_fern", "sunflower", "lilac", "rose_bush", "peony", "pitcher_plant"]:
    B.append((n + ":low", two(n), 0, True, "shovel"))
    B.append((n + ":up", two(n), 1, True, "shovel"))
for h in ("double_bot", "double_top"):
    pass
B.append(("seagrass:dbot", [(0, 'seagrass ["sea_grass_type"="double_bot"]'), (1, 'seagrass ["sea_grass_type"="double_top"]')], 0, True, "shovel"))
B.append(("seagrass:dtop", [(0, 'seagrass ["sea_grass_type"="double_bot"]'), (1, 'seagrass ["sea_grass_type"="double_top"]')], 1, True, "shovel"))
for n in ["short_grass", "fern", "seagrass", "short_dry_grass", "tall_dry_grass", "deadbush", "hanging_roots", "crimson_roots", "warped_roots", "nether_sprouts", "glow_lichen", "vine", "web", "weeping_vines", "twisting_vines", "cave_vines", "kelp", "bush", "leaf_litter", "firefly_bush", "spore_blossom", "pale_hanging_moss", "moss_carpet", "pale_moss_carpet", "sweet_berry_bush", "sculk_vein", "big_dripleaf", "wheat", "beetroot", "cactus", "sea_pickle", "mangrove_roots", "dead_bush"]:
    one(n, True, "shovel")
for n in LEAVES:
    one(n, True, "axe", f'{n} ["persistent_bit"=true]')
for n in ["white_wool", "white_carpet", "snow_layer", "snow", "grass_block", "mycelium", "podzol", "grass_path", "dirt_with_roots", "dirt", "clay", "gravel", "sand", "soul_sand", "farmland"]:
    one(n, n.endswith("wool") or n.endswith("carpet"), "shovel")
for n in ["glass", "glass_pane", "white_stained_glass", "white_stained_glass_pane", "tinted_glass", "hard_glass", "packed_ice", "blue_ice", "stone", "cobblestone", "deepslate", "cobbled_deepslate", "granite", "calcite", "tuff", "coal_ore", "iron_ore", "gold_ore", "copper_ore", "diamond_ore", "emerald_ore", "lapis_ore", "redstone_ore", "nether_gold_ore", "quartz_ore", "deepslate_coal_ore", "deepslate_iron_ore", "deepslate_gold_ore", "deepslate_copper_ore", "deepslate_diamond_ore", "deepslate_emerald_ore", "deepslate_lapis_ore", "deepslate_redstone_ore", "ancient_debris", "sculk", "sculk_catalyst", "sculk_sensor", "sculk_shrieker", "large_amethyst_bud", "medium_amethyst_bud", "small_amethyst_bud", "amethyst_cluster", "budding_amethyst", "amethyst_block", "ender_chest", "mob_spawner", "infested_stone", "infested_deepslate", "sea_lantern", "glowstone", "gilded_blackstone", "campfire", "soul_campfire", "reinforced_deepslate", "crying_obsidian", "turtle_egg", "sponge", "nether_wart_block", "shroomlight", "bamboo", "sugar_cane", "coral_block", "tube_coral_block", "tube_coral", "tube_coral_fan", "bubble_coral", "bone_block", "melon_block", "stone_stairs", "stone_slab", "stonebrick", "mossy_cobblestone", "lit_redstone_ore", "bee_nest", "beehive", "jukebox", "decorated_pot", "chiseled_bookshelf", "lantern", "stone_button", "ice", "frog_spawn", "creaking_heart", "resin_clump", "resin_block", "cherry_log", "mud", "packed_mud", "snow_layer"]:
    one(n, False, "pickaxe")
for n in ["bookshelf", "pumpkin", "carved_pumpkin", "lit_pumpkin", "brown_mushroom_block", "red_mushroom_block", "mushroom_stem", "oak_log", "oak_planks", "chest", "crafting_table", "ladder", "oak_door", "cocoa", "brown_mushroom", "red_mushroom", "melon_stem", "pumpkin_stem", "oak_sapling", "composter", "barrel", "beehive", "bee_nest", "chorus_flower", "chorus_plant"]:
    if n in ("brown_mushroom_block", "red_mushroom_block"):
        one(n, False, "axe", f'{n} ["huge_mushroom_bits"=14]')
    elif n == "mushroom_stem":
        one(n, False, "axe", f'{n} ["huge_mushroom_bits"=15]')
    else:
        one(n, False, "axe")
seen = set(); BB = []
for b in B:
    if b[0] in seen: continue
    seen.add(b[0]); BB.append(b)
# 重複した名前（先に shovel で出たもの）は先勝ち
which = sys.argv[1]
EXTRA = [("web", "diamond_sword", False), ("web", "diamond_sword", True), ("web", "diamond_pickaxe", False), ("web", "shears", True), ("vine", "diamond_axe", True), ("vine", "shears", False), ("weeping_vines", "shears", False), ("weeping_vines", "", False), ("twisting_vines", "shears", False), ("glow_lichen", "diamond_pickaxe", True), ("glow_lichen", "", False), ("tall_grass", "diamond_hoe", False), ("deadbush", "diamond_sword", False), ("seagrass", "shears", False)]
order = {"ice": 0}
def tools(b):
    if which == "extra": return [("x", None)]
    out = []
    if which in ("hand", "all"): out.append(("hand", None))
    if (which in ("shears", "all")) and b[3]: out.append(("shears", "shears"))
    if which in ("silk", "all"): out.append(("silk", f"diamond_{b[4]} 1"))
    return out
c = ["gamemode survival", "weather clear", "time set 6000", "gamerule domobspawning false", "gamerule randomtickspeed 0", "gamerule dotiledrops true",
     "fill -3 119 -3 3 119 5 stone", "fill -3 120 -3 3 125 5 air", "setblock 0 119 2 dirt", "tp @s 0.5 120 0.5", "!at 0.5 121.62 0.5", "effect @s haste 9999 100 true", "effect @s resistance 9999 5 true", "say w", "say w"]
skip = sys.argv[2] if len(sys.argv) > 2 else ""
if which == "extra":
    BB = []
    for i, (n, it, sk) in enumerate(EXTRA):
        bb = [x for x in B if x[0].split(":")[0] == n][0]
        BB.append((f"{n}~{it or 'hand'}{'+silk' if sk else ''}", bb[1], bb[2], bb[3], bb[4], it, sk))
for b in BB:
    for tn, item in tools(b):
        if which == "extra": item = b[5] or None
        lab = f"{b[0]}@{tn}"
        c += ["clear @s", "kill @e[type=item]", f"say R {lab}"]
        if item:
            it = item.split()[0]
            c += [f"replaceitem entity @s slot.hotbar 0 {it}", "say w"]
            if tn == "silk" or (which == "extra" and b[6]): c += ["enchant @s silk_touch 1", "say w"]
        for dy, s in b[1]:
            c.append(f"setblock 0 {120 + dy} 2 {s}")
        c += ["say w", f"!break 0 12 0 {120 + b[2]} 2", "say w", "say w", f"say T {lab}", f"testforblock 0 {120 + b[2]} 2 air", f"testforblock 0 {120 + (1 - b[2]) if len(b[1]) > 1 else 120} 2 air", "say w"]
        c += ["fill 0 120 2 0 122 2 air"]
c += ["say w", "say END"]
print("|".join(c))
