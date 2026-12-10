#!/usr/bin/env python3
"""手で使う・ディスペンサーの補い（スポーンエッグの音・粉雪/硫黄キューブのバケツ・向き違いのディスペンサー・シュルカーの向き・ブラシ）
    hand2.py gen bds|kds > cmds.txt"""
import sys
X = 6700

def gen(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule tntexplodes true", "gamerule domobspawning false", "gamerule randomtickspeed 0",
         "difficulty normal", "gamemode survival", "clear @s", f"tp @s {X}.5 120 2.5 180 0"] + ["say w"] * nw
    floor = [f"fill {X - 8} 119 -8 {X + 30} 119 8 glass", f"fill {X - 8} 119 -8 {X + 30} 119 8 stone", f"fill {X - 8} 120 -8 {X + 30} 126 8 air", f"tp @s {X}.5 120 2.5 180 0"]
    c += floor + ["say w"] * 8 + floor + [f"!at {X}.5 121.62 2.5", "!hold 3", "say w"]
    clean = ["kill @e[type=!player]", f"fill {X - 3} 120 -4 {X + 30} 125 1 air", "clear @s", "say w", "kill @e[type=!player]", "say w"]
    def case(name, setup, act, wait=8, inv=False):
        return clean + setup + ["say w", f"say CASE_{name}"] + act + ["say w"] * wait + (["!inv", "say w"] if inv else []) + ["say END"]
    hold = lambda it: [f"replaceitem entity @s slot.hotbar 0 {it} 1"]
    use_floor = [f"!use 0 {X} 119 0 1"]
    for mob in ["cow", "allay", "axolotl", "bat", "zombie"]:
        c += case(f"egg_{mob}", hold(f"{mob}_spawn_egg"), use_floor)
    c += case("psnow_place", hold("powder_snow_bucket"), use_floor, inv=True)
    c += case("psnow_take", [f"setblock {X} 120 0 powder_snow"] + hold("bucket"), [f"!use 0 {X} 120 0 1"], inv=True)
    c += case("psnow_take_side", [f"setblock {X} 120 0 powder_snow"] + hold("bucket"), [f"!use 0 {X} 120 0 3"], inv=True)
    c += case("scube_release", hold("sulfur_cube_bucket"), use_floor, inv=True)
    c += case("scube_catch_bucket", [f"summon sulfur_cube {X} 120 0"] + hold("bucket"), ["!touch 0 sulfur_cube"], inv=True)
    c += case("scube_catch_water", [f"summon sulfur_cube {X} 120 0"] + hold("water_bucket"), ["!touch 0 sulfur_cube"], inv=True)
    c += case("chest_boat_alias", [f"replaceitem entity @s slot.hotbar {d} chest_boat 1 {d}" for d in range(9)], [], wait=2, inv=True)
    # ディスペンサー: 並べて一度に動かす（x を 3 ずつ空ける）
    def row(name, item, n, face=3, y=120, extra=None, wait=10):
        s = []
        for k in range(n):
            x = X + 3 * k
            s += [f"setblock {x} {y} -1 dispenser [\"facing_direction\"={face}]", f"replaceitem block {x} {y} -1 slot.container 0 {item} 1"]
        return case(name, s + (extra or []), [f"fill {X} {y} -2 {X + 3 * (n - 1)} {y} -2 redstone_block"], wait=wait)
    # モブが歩いて前のブロックから出ないように囲う
    pen = [f"setblock {X - 1} 120 0 glass", f"setblock {X + 1} 120 0 glass", f"setblock {X} 120 1 glass"]
    c += row("d_fire_charge", "fire_charge", 8)
    c += row("d_trident", "trident", 6)
    c += row("d_arrow", "arrow", 6)
    c += row("d_egg_up", "cow_spawn_egg", 1, face=1, y=122)
    c += row("d_egg_down", "cow_spawn_egg", 1, face=0, y=124)
    c += row("d_egg_east", "cow_spawn_egg", 1, face=5, y=122)
    c += row("d_shulker_air_below", "red_shulker_box", 1, y=123)
    c += row("d_shulker_up", "red_shulker_box", 1, face=1, y=122)
    c += row("d_brush_armadillo", "brush", 1, extra=pen + [f"summon armadillo {X} 120 0"], wait=12)
    c += row("d_shears_sheep", "shears", 1, extra=pen + [f"summon sheep {X} 120 0"], wait=12)
    c += row("d_bonemeal_grass", "bone_meal", 1, extra=[f"setblock {X} 119 0 grass_block"], wait=10)
    c += row("d_glass_bottle_water", "glass_bottle", 1, extra=[f"setblock {X} 120 0 water"], wait=10)
    c += row("d_bucket_water", "bucket", 1, extra=[f"setblock {X} 120 0 water"], wait=10)
    c += row("d_bucket_psnow", "bucket", 1, extra=[f"setblock {X} 120 0 powder_snow"], wait=10)
    c += row("d_flint_tnt", "flint_and_steel", 1, extra=[f"setblock {X} 120 0 tnt"], wait=6)
    c += clean + [f"fill {X - 8} 120 -8 {X + 30} 126 8 air", "gamerule domobspawning true", "gamerule randomtickspeed 1", "say END"]
    print("|".join(c))

if __name__ == "__main__":
    gen(sys.argv[2])
