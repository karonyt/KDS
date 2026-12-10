#!/usr/bin/env python3
"""ディスペンサーの点検 その 2: 前に相手やブロックがあるとき（水の上のボート・レールのトロッコ・防具立て・モブ・蜂の巣・銅・作物など）。
    disp2.py gen bds|kds > cmds.txt     disp2.py res <ログ> > 結果（BDS と KDS で diff）
ディスペンサーは (X,120,-1) 南向き・前は (X,120,0)。モブは前のブロックにガラスで囲って出す。"""
import re, sys
X = 6800
F = f"{X} 120 0"

def cases():
    pen = [f"setblock {X - 1} 120 0 glass", f"setblock {X + 1} 120 0 glass", f"setblock {X} 120 1 glass"]
    water = pen + [f"setblock {F} water"]
    mob = lambda m: pen + [f"summon {m} {X} 120 0"]
    c = [
        ("boat_water", "oak_boat", water), ("boat_water_below", "oak_boat", [f"setblock {X} 118 0 glass", f"setblock {X - 1} 119 0 glass", f"setblock {X} 119 0 water"]),
        ("chest_boat_water", "oak_chest_boat", water), ("raft_water", "bamboo_raft", water), ("boat_stone", "oak_boat", [f"setblock {F} stone"]),
        ("minecart_rail", "minecart", [f"setblock {F} rail"]), ("chest_minecart_rail", "chest_minecart", [f"setblock {F} rail"]),
        ("tnt_minecart_rail", "tnt_minecart", [f"setblock {F} rail"]), ("hopper_minecart_rail", "hopper_minecart", [f"setblock {F} rail"]),
        ("minecart_powered_rail", "minecart", [f"setblock {F} golden_rail"]), ("minecart_stone", "minecart", [f"setblock {F} stone"]),
        ("stand_helmet", "iron_helmet", mob("armor_stand")), ("stand_chest", "diamond_chestplate", mob("armor_stand")), ("stand_boots", "leather_boots", mob("armor_stand")),
        ("stand_pumpkin", "carved_pumpkin", mob("armor_stand")), ("stand_skull", "skeleton_skull", mob("armor_stand")), ("stand_wither_skull", "wither_skeleton_skull", mob("armor_stand")),
        ("stand_elytra", "elytra", mob("armor_stand")), ("stand_shield", "shield", mob("armor_stand")), ("stand_turtle", "turtle_helmet", mob("armor_stand")),
        ("stand_sword", "iron_sword", mob("armor_stand")),
        ("zombie_helmet", "iron_helmet", mob("zombie")), ("pig_saddle", "saddle", mob("pig")), ("horse_saddle", "saddle", mob("horse")),
        ("horse_armor", "iron_horse_armor", mob("horse")), ("donkey_chest", "chest", mob("donkey")), ("llama_carpet", "red_carpet", mob("llama")),
        ("ghast_harness", "white_harness", [f"summon happy_ghast {X} 120 0"]),
        ("shears_snow_golem", "shears", mob("snow_golem")), ("shears_mooshroom", "shears", mob("mooshroom")), ("shears_bogged", "shears", mob("bogged")),
        ("shears_beehive", "shears", [f"setblock {F} beehive [\"honey_level\"=5]"]), ("shears_bee_nest", "shears", [f"setblock {F} bee_nest [\"honey_level\"=5]"]),
        ("shears_beehive_empty", "shears", [f"setblock {F} beehive"]), ("bottle_beehive", "glass_bottle", [f"setblock {F} beehive [\"honey_level\"=5]"]),
        ("honeycomb_copper", "honeycomb", [f"setblock {F} copper_block"]), ("honeycomb_cut_copper", "honeycomb", [f"setblock {F} exposed_cut_copper"]),
        ("honeycomb_stone", "honeycomb", [f"setblock {F} stone"]),
        ("bonemeal_wheat", "bone_meal", [f"setblock {X} 119 0 farmland", f"setblock {F} wheat"]), ("bonemeal_sapling", "bone_meal", [f"setblock {X} 119 0 dirt", f"setblock {F} oak_sapling"]),
        ("bonemeal_grass_block", "bone_meal", [f"setblock {F} grass_block"]),
        ("flint_candle", "flint_and_steel", [f"setblock {F} candle"]), ("flint_campfire", "flint_and_steel", [f"setblock {F} campfire [\"extinguished\"=true]"]),
        ("flint_stone", "flint_and_steel", [f"setblock {F} stone"]), ("fire_charge_candle", "fire_charge", [f"setblock {F} candle"]),
        ("water_bottle_dirt", "potion", [f"setblock {F} dirt"]), ("water_bottle_coarse", "potion", [f"setblock {F} coarse_dirt"]), ("water_bottle_stone", "potion", [f"setblock {F} stone"]),
        ("glowstone_anchor", "glowstone", [f"setblock {F} respawn_anchor"]), ("glowstone_stone", "glowstone", [f"setblock {F} stone"]),
        ("water_bucket_cauldron", "water_bucket", [f"setblock {F} cauldron"]), ("bucket_lava", "bucket", pen + [f"setblock {F} lava"]),
        ("bucket_cauldron_water", "bucket", [f"setblock {F} cauldron", f"setblock {F} water_cauldron"]),
        ("cod_egg_water", "cod_spawn_egg", water), ("shulker_stone", "red_shulker_box", [f"setblock {F} stone"]),
        ("water_bucket_stone", "water_bucket", [f"setblock {F} stone"]), ("tnt_stone", "tnt", [f"setblock {F} stone"]),
        ("cow_egg_stone", "cow_spawn_egg", [f"setblock {F} stone"]), ("arrow_stone", "arrow", [f"setblock {F} stone"]),
    ]
    # その 2: 着せる相手と物の組み合わせ
    worn = pen + [f"summon armor_stand {X} 120 0", f"replaceitem entity @e[type=armor_stand,r=20] slot.armor.head 0 iron_helmet"]
    c2 = [
        ("stand_leggings", "iron_leggings", mob("armor_stand")), ("stand_stone", "stone", mob("armor_stand")), ("stand_stick", "stick", mob("armor_stand")),
        ("stand_pickaxe", "diamond_pickaxe", mob("armor_stand")), ("stand_bow", "bow", mob("armor_stand")), ("stand_totem", "totem_of_undying", mob("armor_stand")),
        ("stand_worn_helmet", "golden_helmet", worn), ("stand_copper", "copper_chestplate", mob("armor_stand")), ("stand_chain", "chainmail_boots", mob("armor_stand")),
        ("stand_banner", "banner", mob("armor_stand")),
        ("zombie_sword", "iron_sword", mob("zombie")), ("zombie_shield", "shield", mob("zombie")), ("zombie_pumpkin", "carved_pumpkin", mob("zombie")),
        ("zombie_leggings", "golden_leggings", mob("zombie")), ("zombie_boots", "netherite_boots", mob("zombie")), ("zombie_elytra", "elytra", mob("zombie")),
        ("cow_helmet", "iron_helmet", mob("cow")), ("villager_helmet", "iron_helmet", mob("villager")), ("skeleton_helmet", "leather_helmet", mob("skeleton")),
        ("pig_helmet", "iron_helmet", mob("pig")), ("stand_stone_sword", "stone_sword", worn),
        ("tnt_water", "tnt", water), ("strider_saddle", "saddle", mob("strider")), ("camel_saddle", "saddle", mob("camel")),
        ("cow_egg_water", "cow_spawn_egg", water), ("salmon_egg_water", "salmon_spawn_egg", water), ("flint_soul_campfire", "flint_and_steel", [f"setblock {F} soul_campfire [\"extinguished\"=true]"]),
        ("flint_lit_candle", "flint_and_steel", [f"setblock {F} candle [\"lit\"=true]"]), ("flint_water", "flint_and_steel", water),
        ("bonemeal_stone", "bone_meal", [f"setblock {F} stone"]), ("bonemeal_water", "bone_meal", water),
        ("honeycomb_waxed", "honeycomb", [f"setblock {F} waxed_copper"]), ("honeycomb_door", "honeycomb", [f"setblock {F} copper_trapdoor"]),
        ("glowstone_full_anchor", "glowstone", [f"setblock {F} respawn_anchor [\"respawn_anchor_charge\"=4]"]),
        ("water_bottle_rooted", "potion", [f"setblock {F} dirt_with_roots"]), ("water_bottle_grass", "potion", [f"setblock {F} grass_block"]),
        ("bottle_bee_nest_low", "glass_bottle", [f"setblock {F} bee_nest [\"honey_level\"=3]"]),
    ]
    # その 3: どのモブが着るか・防具立てが手に持つ物
    zworn = pen + [f"summon zombie {X} 120 0", f"replaceitem entity @e[type=zombie,r=20] slot.armor.head 0 leather_helmet"]
    c3 = [(f"{m}_helmet", "iron_helmet", mob(m)) for m in ["skeleton", "husk", "stray", "drowned", "piglin", "zombie_villager", "wither_skeleton", "pillager", "vindicator", "zombie_pigman", "bogged", "enderman", "fox", "allay", "witch", "piglin_brute", "evocation_illager"]]
    c3 += [("skeleton_leather", "leather_helmet", mob("skeleton")), ("zombie_leather", "leather_helmet", mob("zombie")), ("skeleton_leather2", "leather_helmet", mob("skeleton")),
           ("zombie_stick", "stick", mob("zombie")), ("zombie_stone", "stone", mob("zombie")), ("zombie_worn_iron", "iron_helmet", zworn), ("skeleton_sword", "iron_sword", mob("skeleton")),
           ("fox_sword", "iron_sword", mob("fox")), ("zombie_totem", "totem_of_undying", mob("zombie"))]
    c3 += [(f"stand_{i}", i, mob("armor_stand")) for i in ["fishing_rod", "bone", "blaze_rod", "carrot_on_a_stick", "mace", "crossbow", "wooden_hoe", "golden_axe", "iron_shovel", "spyglass", "warped_fungus_on_a_stick", "wooden_spear", "breeze_rod", "lead", "bamboo", "torch", "white_wool", "dragon_head", "player_head"]]
    if len(sys.argv) > 3 and sys.argv[3] == "3":
        return c3
    if len(sys.argv) > 3 and sys.argv[3] == "2":
        return c2
    return c

def gen(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 18000", "gamerule tntexplodes true", "gamerule domobspawning false",
         "gamerule randomtickspeed 0", "difficulty normal", "gamemode creative", f"tp @s {X}.5 122 8.5 180 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 10 stone", f"fill {X - 6} 120 -6 {X + 6} 126 10 air", f"fill {X} 120 8 {X} 121 8 stone"]
    c += [f"fill {X - 6} 119 -6 {X + 6} 119 10 glass"] + floor + [f"tp @s {X}.5 122 8.5 180 0"] + ["say w"] * 8 + [f"!at {X}.5 123.62 8.5", "!hold 3", "say w", "say w"]
    for name, item, setup in cases():
        c += ["kill @e[type=!player]"] + floor + ["say w", "kill @e[type=!player]"] + setup + [
            f"setblock {X} 120 -1 dispenser [\"facing_direction\"=3]", f"replaceitem block {X} 120 -1 slot.container 0 {item} 1", "say w", "say w", "say w",
            f"say CASE_{name}", f"setblock {X} 120 -2 redstone_block"] + ["say w"] * 9 + [f"testforblock {F} air", "say END"]
    c += ["kill @e[type=!player]"] + floor + ["gamerule domobspawning true", "gamerule randomtickspeed 1", "gamemode survival", "say END"]
    print("|".join(c))

def res(path):
    cur = None
    for l in open(path, errors="replace"):
        l = re.sub(r"^\[\S+\] ", "", l.rstrip("\n"))
        l = re.sub(r" @\d+:[\d.]+$", "", l)
        m = re.match(r"> say CASE_(\S+)", l)
        if m:
            cur, ev = m.group(1), []
            continue
        if cur is None:
            continue
        if l.startswith("> say END"):
            print("##", cur)
            for e in sorted(set(ev)):
                print("  " + e)
            cur = None
            continue
        if re.match(r"(値 |文字\(|> |細かく動いた|モブが動いた|動いた |体力|時刻|ホットバー|持ち物|返事 ok=true|属性|消えた|拾った|メタ |エンティティ )", l):
            continue
        if "disappeared" in l or "reappeared" in l or re.match(r"音 (step|ambient|say|flop|takeoff|fall)", l):
            continue
        m = re.match(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)", l)
        if m and (int(m.group(3)) < 0 or abs(int(m.group(1)) - X) > 0 or int(m.group(3)) > 0):
            continue
        l = re.sub(r"rid=\d+", "rid=N", l)
        l = re.sub(r"速さ=.*", "", l)
        l = re.sub(r"物が出た: (id=-?\d+ 数=\d+).*", r"物 \1", l)
        l = l.replace('ent=":"', 'ent=""')
        ev.append(l[:210])

if __name__ == "__main__":
    if sys.argv[1] == "gen":
        gen(sys.argv[2])
    else:
        res(sys.argv[2])
