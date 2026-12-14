#!/usr/bin/env python3
"""thr.py bds|kds : 壊れる最小の tick 数を比べる（ネザライトのツルハシ効率 V・採掘速度上昇レベル違い）"""
import sys
srv=sys.argv[1]
na,nw=(60,20) if srv=="bds" else (10,6)
X,Y,Z=3000,100,3002
c=["say a"]*na+["gamemode survival","gamerule dodaylightcycle false","clear @s","tp @s 3004.5 100 3000.5"]+["say w"]*nw
c+=[f"fill {X-8} {Y-1} {Z-8} {X+16} {Y-1} {Z+4} stone",f"fill {X-8} {Y} {Z-8} {X+16} {Y+3} {Z+4} air","tp @s 3004.5 100 3000.5","!at 3004.5 101.62 3000.5",
    "replaceitem entity @s slot.hotbar 0 netherite_pickaxe","say w","enchant @s efficiency 5","say w","say w"]
hastes=[-1,0,1,3,254,255]
blocks=["obsidian","deepslate","basalt","stone"]
Ns=[0,1,2,3,4,6,10,20,30,40,45]
for h in hastes:
    c+=["effect @s clear","say w"]
    if h>=0: c.append(f"effect @s haste 99999 {h} true")
    c+=["say w","say w"]
    for b in blocks:
        for n in Ns:
            c+=[f"setblock {X+2} {Y} {Z} {b}",f"say CASE_{h}_{b}_{n}",f"!break 0 {n} {X+2} {Y} {Z}","say w","say w"]
c.append("say END")
print("|".join(c))
