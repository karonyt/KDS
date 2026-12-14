#!/usr/bin/env python3
"""fast.py bds|kds : 速い連続破壊（玄武岩の列をネザライトのツルハシ効率 V＋採掘速度上昇で掘る）の命令列。"""
import sys
srv = sys.argv[1]
na, nw = (60, 20) if srv == "bds" else (10, 6)
X, Y, Z = 3000, 100, 3002
c = ["say a"] * na + ["gamemode survival", "gamerule dodaylightcycle false", "clear @s", "weather clear", "tp @s 3004.5 100 3000.5"] + ["say w"] * nw
c += [f"fill {X-8} {Y-1} {Z-8} {X+16} {Y-1} {Z+4} stone", f"fill {X-8} {Y} {Z-8} {X+16} {Y+3} {Z+4} air", f"tp @s 3004.5 100 3000.5", "!at 3004.5 101.62 3000.5",
      "replaceitem entity @s slot.hotbar 0 netherite_pickaxe", "say w", "enchant @s efficiency 5", "say w", "say w", "!inv"]
tests = [("h0_normal", -1, 1, 0), ("h1_per1", 0, 1, 0), ("h2_per1", 1, 1, 0), ("h255_per1", 254, 1, 0), ("h2_per2", 1, 2, 0), ("h2_per3", 1, 3, 0), ("h255_per3", 254, 3, 0), ("h2_per1_gap1", 1, 1, 1)]
for name, amp, per, gap in tests:
    c += [f"fill {X} {Y} {Z} {X+8} {Y} {Z} basalt", "effect @s clear", "kill @e[type=item]"]
    if amp >= 0:
        c.append(f"effect @s haste 99999 {amp} true")
    c += ["say w", "say w", f"say CASE_{name}"]
    if amp < 0:
        for i in range(9):
            c.append(f"!break 0 2 {X+i} {Y} {Z}")
    else:
        c.append(f"!fastrow 0 {per} {gap} 9 {X} {Y} {Z} 1 0")
    c += ["say w"] * 4 + [f"fill {X} {Y} {Z} {X+8} {Y} {Z} air replace basalt", "say w", f"say END_{name}"]
print("|".join(c))
