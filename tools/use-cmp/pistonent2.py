#!/usr/bin/env python3
"""ピストラ型: 床のトライデントを押した先がブロック・上下・刺さったブロックごと動く・連続（12/14 夜）: pistonent2.py bds|kds > cmds"""
import sys
X = 7000
kind = sys.argv[1]
na, nw = (100, 50) if kind == "bds" else (50, 30)
# 名前, ピストン, 型
CASES = []
for pis in ("piston", "sticky_piston"):
    CASES += [(f"hb_{pis}", pis, "hb"),      # 東へ押す・押した先(X+1)が石
              (f"ub_{pis}", pis, "ub"),      # 上へ押す・上(122)が石
              (f"db_{pis}", pis, "db"),      # 下へ押す・下は床
              (f"hgap_{pis}", pis, "hgap"),  # 東へ押す・先は空気でその先が石（1 マス滑って止まる）
              (f"rep_{pis}", pis, "rep"),    # 連続: 3 回押す（ピストンを置き直しながら東へ送る）
              (f"wallrep_{pis}", pis, "wallrep")]  # 刺さった石ごと 3 回押し引き
c = ["say a"] * na + ["kill @e[type=!player]", "weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
     "gamerule randomtickspeed 0", "gamemode survival", f"tp @s {X}.5 124 20.5 90 0"] + ["say w"] * nw
c += [f"fill {X-4} 119 -4 {X+8} 119 90 stone", f"fill {X-4} 120 -4 {X+8} 120 90 stone", f"fill {X-4} 121 -4 {X+8} 134 90 air"]
c += ["!look 0 90"] + ["say w"] * (20 if kind == "bds" else 150)
def throw(z):
    return ["clear @s", "give @s trident 1", "say w", "say w", f"setblock {X+2} 124 {z} glass", f"tp @s {X+2}.5 125 {z}.5", f"!at {X+2}.5 126.62 {z}.5", "!look 90 70.4", "say w", "say w", "!air 0 15", "!release 0 4", f"tp @s {X+3}.5 121 {z+3}.5"]
def w(n=15): return ["say w"] * n
for i, (nm, pis, t) in enumerate(CASES):
    z = i * 6
    c += [f"say CASE {nm}"]
    if t in ("hb", "hgap", "rep"):
        c += [f"setblock {X-1} 121 {z} {pis} [\"facing_direction\"=4]"]
        c += throw(z) + w()
        if t == "hb": c += [f"setblock {X+1} 121 {z} stone"]
        if t == "hgap": c += [f"setblock {X+2} 121 {z} stone"]
        c += w(5) + [f"say PUSH {nm}", f"setblock {X-2} 121 {z} redstone_block"] + w() + [f"say PULL {nm}", f"setblock {X-2} 121 {z} air"] + w()
        if t == "rep":
            for k in range(1, 3):
                c += [f"setblock {X-1+k} 121 {z} {pis} [\"facing_direction\"=4]", f"setblock {X-2+k} 121 {z} redstone_block", f"say PUSH {nm}{k}"] + w() + [f"say PULL {nm}{k}", f"setblock {X-2+k} 121 {z} air"] + w()
    elif t == "ub":
        c += [f"setblock {X} 120 {z} {pis} [\"facing_direction\"=1]"]
        c += throw(z) + w() + [f"setblock {X} 122 {z} stone"] + w(5) + [f"say PUSH {nm}", f"setblock {X} 119 {z} redstone_block"] + w() + [f"say PULL {nm}", f"setblock {X} 119 {z} stone"] + w()
    elif t == "db":
        c += [f"setblock {X} 122 {z} {pis} [\"facing_direction\"=0]"]
        c += throw(z) + w() + [f"say PUSH {nm}", f"setblock {X} 123 {z} redstone_block"] + w() + [f"say PULL {nm}", f"setblock {X} 123 {z} air"] + w()
    elif t == "wallrep":
        c += [f"setblock {X-1} 122 {z} {pis} [\"facing_direction\"=4]", f"setblock {X} 122 {z} stone"]
        c += ["clear @s", "give @s trident 1", "say w", "say w", f"tp @s {X+3}.5 121 {z}.5", f"!at {X+3}.5 122.62 {z}.5", "!look 90 0", "say w", "say w", "!air 0 15", "!release 0 4", f"tp @s {X+3}.5 121 {z+3}.5", "!look 0 90"] + w()
        for k in range(3):
            c += [f"say PUSH {nm}{k}", f"setblock {X-2} 122 {z} redstone_block"] + w() + [f"say PULL {nm}{k}", f"setblock {X-2} 122 {z} air"] + w()
    c += [f"say DONE {nm}"]
c += ["kill @e[type=!player]", "gamemode survival", "say END"]
print("|".join(c))
