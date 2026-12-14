#!/usr/bin/env python3
"""ピストンで投げ物・落ちている物を押す（刺さったトライデント・矢・落ちている物。12/14）: pistonent.py bds|kds > cmds"""
import sys
X = 7000
kind = sys.argv[1]
na, nw = (100, 50) if kind == "bds" else (50, 30)
# (名前, 物, ピストン, 向き) 向き h=東へ押す（西に置く） u=上へ押す（床に置く）
CASES = []
for ent in ("trident", "arrow", "item"):
    for pis in ("piston", "sticky_piston"):
        for d in ("h", "u"):
            CASES.append((f"{ent}_{pis}_{d}", ent, pis, d))
CASES.append(("trident_wall_piston", "trident", "piston", "w"))
CASES.append(("trident_wall_sticky", "trident", "sticky_piston", "w"))
c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
     "gamerule randomtickspeed 0", "gamemode survival", f"tp @s {X}.5 124 20.5 90 0"] + ["say w"] * nw
c += [f"fill {X-4} 119 -4 {X+4} 119 90 stone", f"fill {X-4} 120 -4 {X+4} 120 90 stone", f"fill {X-4} 121 -4 {X+4} 134 90 air"]
c += ["!look 0 90"] + ["say w"] * (20 if kind == "bds" else 150)
for i, (nm, ent, pis, d) in enumerate(CASES):
    z = i * 6
    if d == "h":
        c += [f"setblock {X-1} 121 {z} {pis} [\"facing_direction\"=4]"]
        rs = f"{X-2} 121 {z}"
    elif d == "u":
        c += [f"setblock {X} 120 {z} {pis} [\"facing_direction\"=1]"]
        rs = f"{X} 119 {z}"
    else:
        c += [f"setblock {X-1} 122 {z} {pis} [\"facing_direction\"=4]", f"setblock {X} 122 {z} stone"]
        rs = f"{X-2} 122 {z}"
    c += [f"say CASE {nm}"]
    if d == "w":
        c += ["clear @s", "give @s trident 1", "say w", "say w", f"tp @s {X+3}.5 121 {z}.5", f"!at {X+3}.5 122.62 {z}.5", "!look 90 0", "say w", "say w", "!air 0 15", "!release 0 4", f"tp @s {X+3}.5 121 {z+3}.5", "!look 0 90"]
    elif ent == "trident":
        c += ["clear @s", "give @s trident 1", "say w", "say w", f"setblock {X+2} 124 {z} glass", f"tp @s {X+2}.5 125 {z}.5", f"!at {X+2}.5 126.62 {z}.5", "!look 90 70.4", "say w", "say w", "!air 0 15", "!release 0 4", f"tp @s {X+3}.5 121 {z+3}.5"]
    elif ent == "arrow":
        c += [f"summon arrow {X}.5 123 {z}.5"]
    else:
        c += [f"setblock {X} 121 {z} dirt" if d == "h" else f"setblock {X} 121 {z} dirt", f"setblock {X} 121 {z} air destroy"] + ["say w"] * 15 + [f"tp @e[type=item] {X}.5 121.2 {z}.5"]
    c += ["say w"] * 15 + [f"say PUSH {nm}", f"setblock {rs} redstone_block"] + ["say w"] * 15
    c += [f"say PULL {nm}", f"setblock {rs} stone" if d == "u" else f"setblock {rs} air"] + ["say w"] * 15
    c += [f"say DONE {nm}"]
c += ["kill @e[type=!player]", "gamemode survival", "say END"]
print("|".join(c))
