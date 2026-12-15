#!/usr/bin/env python3
# 水を含めた（waterlogged）ハーフ・窓板・チェストの上へ 5/10/20 ブロックから落ちる場面の cmds（KDS だけ。python3 slabwater.py > cmds）
# BDS 1.26.70.3 は bot の PlayerAuthInput では落下ダメージを出さないので BDS との一致は測れない。
# 使い方: KARO_CMD_GAP=300 の gtj-walk で流し、"say END_<名前>" の直前の「体力 N」を見る（水ありは 20 のまま、水なしの対照は減る）
Y0=100;Z=0
kinds=[("slab_wl",'oak_slab ["minecraft:vertical_half"="bottom"]',1,Y0+0.5),("slab_dry",'oak_slab ["minecraft:vertical_half"="bottom"]',0,Y0+0.5),
 ("topslab_wl",'oak_slab ["minecraft:vertical_half"="top"]',1,Y0+1.0),("pane_wl",'glass_pane',1,Y0+1.0),("chest_wl",'chest',1,Y0+0.875)]
c=["say a"]*25+["time set 6000","gamerule dodaylightcycle false","gamerule falldamage true","weather clear","difficulty peaceful","say w","say w"]
i=0
for nm,b,wl,g in kinds:
  for h in (5,10,20):
    X0=600+8*i; i+=1
    c+=[f"say CASE_{nm}_{h}","gamemode creative",f"tp @s {X0+0.5} {Y0+3} {Z+0.5}"]+["say w"]*6
    c+=[f"fill {X0-2} {Y0-2} {Z-2} {X0+2} {Y0+h+12} {Z+2} air",f"fill {X0-2} {Y0-2} {Z-2} {X0+2} {Y0-1} {Z+2} stone"]
    if wl: c.append(f"setblock {X0} {Y0} {Z} water")
    c.append(f"setblock {X0} {Y0} {Z} {b}")
    c+=["say w"]*4+[f"tp @s {X0+0.5} {g+h} {Z+0.5}","say w","say w","gamemode survival","effect @s instant_health 1 20 true"]+["say w"]*8
    c+=["say HP0",f"!at {X0+0.5} {g+h+1.62} {Z+0.5}"]
    feet=g+h; vy=0.0
    while True:
      vy=(vy-0.08)*0.98; nf=feet+vy
      if nf<=g: c.append(f"!walk 0 {g-feet:.5f} 0 1"); break
      c.append(f"!walk 0 {nf-feet:.5f} 0 1"); feet=nf
    c+=["!walk 0 0 0 1"]*3+["say w"]*6+[f"say END_{nm}_{h}"]
c+=["say w","say ALLEND"]
print("|".join(c))
