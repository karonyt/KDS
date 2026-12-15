#!/usr/bin/env python3
"""fast2.py bds|kds : 毎 tick 連続の速い破壊（!fr2）を入力の型・採掘速度上昇・ブロック・ゲームモードを変えて流す"""
import sys
srv=sys.argv[1]
na,nw=(60,20) if srv=="bds" else (10,6)
X,Y,Z=3000,100,3002
c=["say a"]*na+["gamemode survival","gamerule dodaylightcycle false","clear @s","weather clear","tp @s 3004.5 100 3000.5"]+["say w"]*nw
c+=[f"fill {X-8} {Y-1} {Z-8} {X+16} {Y-1} {Z+4} stone",f"fill {X-8} {Y} {Z-8} {X+16} {Y+3} {Z+4} air","tp @s 3004.5 100 3000.5","!at 3004.5 101.62 3000.5",
    "replaceitem entity @s slot.hotbar 0 netherite_pickaxe","say w","enchant @s efficiency 5","say w","say w"]
tests=[]
for h in (-1,0,1,255):
    for mode,per in ((0,1),(1,1),(2,1),(3,1),(4,1),(5,1),(6,1),(0,3),(5,3)):
        tests.append((f"h{h}_m{mode}_p{per}","basalt","survival",h,mode,per))
for h in (-1,1):
    tests.append((f"obs_h{h}","obsidian","survival",h,0,1))
tests.append(("bedrock_surv","bedrock","survival",1,0,1))
tests.append(("basalt_creative","basalt","creative",-1,0,1))
tests.append(("basalt_adventure","basalt","adventure",1,0,1))
cur=None
for name,blk,gm,h,mode,per in tests:
    c+=[f"gamemode {gm}",f"fill {X} {Y} {Z} {X+8} {Y} {Z} {blk}","effect @s clear","kill @e[type=item]"]
    if h>=0: c.append(f"effect @s haste 99999 {h} true")
    c+=["say w","say w",f"say CASE_{name}",f"!fr2 0 {mode} {per} 0 9 {X} {Y} {Z} 1 0"]
    c+=["say w"]*4+[f"fill {X} {Y} {Z} {X+8} {Y} {Z} air replace {blk}","say w",f"say END_{name}"]
print("|".join(c))
