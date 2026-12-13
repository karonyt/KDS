#!/usr/bin/env python3
# 流れる水・溶岩を ScriptAPI でどう見るかの列（script-flow.sh から）
# 流れる水・溶岩を ScriptAPI でどう見るか（BDS と KDS で同じ列）。出力: 1 行 1 コマンド（!wait ms は待つ）
Y=150; Z=800
c=["tickingarea add 500 140 790 600 160 820 flt", "!wait 3000",
   f"fill 498 {Y-1} {Z-2} 560 {Y+1} {Z+2} stone", "!wait 500"]
cases=[("A","water"),("B","flowing_water"),("C",'water ["liquid_depth"=3]'),("D",'flowing_water ["liquid_depth"=3]'),
       ("E","lava"),("F","flowing_lava"),("G",'flowing_lava ["liquid_depth"=2]'),("H",'water ["liquid_depth"=8]'),("I",'flowing_water ["liquid_depth"=9]')]
for i,(t,b) in enumerate(cases):
    x=500+i*3
    c+=[f"setblock {x} {Y} {Z} {b}"]
c+=["!wait 300"]
for i,(t,b) in enumerate(cases):
    c+=[f"scriptevent oh:fl {500+i*3} {Y} {Z} {t}"]
# 本当に流れた水と溶岩: 開いた床に flowing_water・flowing_lava を置いて 6 秒待ち、並びを読む
c+=[f"fill 528 {Y-1} {Z-5} 546 {Y-1} {Z+5} stone", f"fill 528 {Y} {Z-5} 546 {Y+2} {Z+5} air", f"setblock 532 {Y} {Z} flowing_water", f"setblock 540 {Y} {Z} flowing_lava", "!wait 6000"]
c+=[f"scriptevent oh:fl {x} {Y} {Z} x{x}" for x in (531,532,533,534,535,538,540,541,542)]
# setType / setPermutation で置く
c+=[f"scriptevent oh:set 550 {Y} {Z} minecraft:flowing_water", f"scriptevent oh:setp 553 {Y} {Z} minecraft:flowing_water 3",
    f"scriptevent oh:set 556 {Y} {Z} minecraft:flowing_lava", f"scriptevent oh:setp 559 {Y} {Z} minecraft:water 5", "!wait 300",
    "scriptevent oh:types"]
import sys
if len(sys.argv) > 1 and sys.argv[1] == "probe":
    pre = ["/gamemode creative @s", "/tp @s 510 152 812", "!pos 510.5 152 812.5", "!wait 2000"]
    print("|".join(pre + [l if l.startswith("!") else "/" + l for l in c] + ["!wait 2000"]))
else:
    print("\n".join(c))
