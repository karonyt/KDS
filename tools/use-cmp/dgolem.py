#!/usr/bin/env python3
"""ディスペンサーがかぼちゃ・頭を出して組み立てる: 形を setblock で作り、最後の 1 個をディスペンサーから出す。
    dgolem.py gen bds|kds > cmds.txt    結果は golem.py res <ログ>"""
import sys
X = 6400

def gen(kind):
    na, nw = (100, 60) if kind == "bds" else (50, 6)
    c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false", "gamerule mobgriefing false",
         "difficulty normal", "clear @s", f"tp @s {X}.5 120 4.5 180 0"] + ["say w"] * nw
    floor = [f"fill {X - 6} 119 -6 {X + 6} 119 6 glass", f"fill {X - 6} 119 -6 {X + 6} 119 6 stone", f"fill {X - 6} 120 -6 {X + 6} 126 6 air", f"tp @s {X}.5 120 4.5 180 0"]
    c += floor + ["say w"] * 8 + floor + ["say w"]
    T = lambda b: [f"setblock {X} 120 0 {b}", f"setblock {X} 121 0 {b}", f"setblock {X - 1} 121 0 {b}", f"setblock {X + 1} 121 0 {b}"]
    # (名前, 形, 入れる物, ディスペンサーの高さ)
    cases = [
        ("iron_carved", T("iron_block"), "carved_pumpkin", 122),
        ("iron_lit", T("iron_block"), "lit_pumpkin", 122),
        ("iron_plain_pumpkin", T("iron_block"), "pumpkin", 122),
        ("none_carved", [], "carved_pumpkin", 122),
        ("none_carved_floor", [], "carved_pumpkin", 120),
        ("snow_carved", [f"setblock {X} 120 0 snow", f"setblock {X} 121 0 snow"], "carved_pumpkin", 122),
        ("copper_carved", [f"setblock {X} 120 0 copper_block"], "carved_pumpkin", 121),
        ("wither", T("soul_sand") + [f"setblock {X - 1} 122 0 wither_skeleton_skull", f"setblock {X + 1} 122 0 wither_skeleton_skull"], "wither_skeleton_skull", 122),
        ("none_wither_skull", [], "wither_skeleton_skull", 122),
        ("none_wither_skull_floor", [], "wither_skeleton_skull", 120),
        ("none_skeleton_skull_floor", [], "skeleton_skull", 120),
    ]
    for name, build, item, y in cases:
        c += ["kill @e[type=!player]", f"fill {X - 2} 120 -2 {X + 2} 124 1 air", "say w", "say w"] + build + [
            f"setblock {X} {y} -1 dispenser [\"facing_direction\"=3]", f"replaceitem block {X} {y} -1 slot.container 0 {item} 1", "say w", "say w",
            f"say CASE_{name}", f"setblock {X} {y} -2 redstone_block"] + ["say w"] * 10 + [f"testforblock {X} {y} 0 air", f"testforblock {X} 120 0 air", "say END"]
    c += ["kill @e[type=!player]", f"fill {X - 2} 120 -2 {X + 2} 124 1 air", "gamerule domobspawning true", "say END"]
    print("|".join(c))

if __name__ == "__main__":
    gen(sys.argv[2])
