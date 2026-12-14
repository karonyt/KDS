#!/usr/bin/env python3
import os
# 階段を降りる場面の cmds を作る。python3 gen.py > cmds
import sys
X0=600; Y0=100; Z=0
V=0.2806
def build(kind,n):
    c=[]
    c.append(f"fill {X0-6} {Y0-n-3} {Z-3} {X0+n+8} {Y0+6} {Z+3} air")
    c.append(f"fill {X0-6} {Y0-n-3} {Z-3} {X0+n+8} {Y0-n} {Z+3} stone")   # 底
    c.append(f"fill {X0-6} {Y0} {Z-2} {X0-1} {Y0} {Z+2} stone")           # 台 top=Y0+1
    for i in range(n):
        if kind=="stair":
            c.append(f"setblock {X0+i} {Y0-i} {Z} oak_stairs [\"weirdo_direction\"=1]")
            c.append(f"fill {X0+i} {Y0-n} {Z} {X0+i} {Y0-i-1} {Z} stone")
        elif kind=="drop":
            pass
        elif kind=="slab":
            # 下付きハーフ 2 枚ぶんで 1 段 → 0.5 ずつ降りる
            pass
    return c
def top(kind,n,x):
    # 床の高さ（足の高さ）
    if x<X0: return Y0+1
    i=int(x-X0)
    if kind=="stair":
        if i>=n: return Y0-n+1 if False else Y0-n+1
        f=x-X0-i
        return (Y0-i+1) if f<0.5 else (Y0-i+0.5)
    if kind=="drop":
        return Y0+1 if x<X0+1 else Y0-n+1
    if kind=="block":
        if i>=n: return Y0-n+1
        return Y0-i+1 if False else Y0-i
    return Y0+1
def ground(kind,n,x):
    return max(top(kind,n,x-0.3),top(kind,n,x+0.3),top(kind,n,x))
def sim(kind,n,jump_at=None,ticks=60):
    x=X0-3.0; feet=Y0+1.0; vy=0.0; og=True
    out=[]
    for t in range(ticks):
        x+=V
        if jump_at is not None and t==jump_at and og:
            vy=0.42
        else:
            vy=(vy-0.08)*0.98 if not og or vy!=0 else -0.0784
        nf=feet+vy
        g=ground(kind,n,x)
        if nf<=g:
            nf=g-(float(os.environ.get('PEN','0')) if not og else 0.0); vy=0.0; og=True
        else:
            og=False
        out.append((V,nf-feet,0.0)); feet=nf
        if x>X0+n+2: break
    return out
def case(name,kind,n,jump_at=None):
    c=[f"say CASE_{name}","gamemode creative",f"tp @s {X0-3.0} {Y0+3} {Z+0.5}"]+["say w"]*8
    c+=build(kind,n)
    c+=["say w"]*12+[f"tp @s {X0-3.0} {Y0+1} {Z+0.5}","say w","say w","testforblock 602 99 0 air","testforblock 602 98 0 oak_stairs","testforblock 603 98 0 air","testforblock 601 99 0 oak_stairs","gamemode survival","effect @s instant_health 1 20 true","effect @s saturation 100 20 true"]+["say w"]*10+[
        f"!at {X0-3.0} {Y0+1+1.62} {Z+0.5}","!sprint on"]
    for dx,dy,dz in sim(kind,n,jump_at):
        c.append(f"!walk {dx:.5f} {dy:.5f} {dz:.1f} 1")
    c+=["!sprint off","say w","say w","say w","say w","say w","say END"]
    return c
import os
sel=os.environ.get("CASES")
cases=[("drop10","drop",12,None),("stair12","stair",12,None),("stair12_jump","stair",12,5),("stair12_jump2","stair",12,12),("block6","block",6,None),("block6_jump","block",6,5)]
cases=[c for c in cases if not sel or c[0] in sel.split(",")]
cmds=["say a"]*25+["time set 6000","gamerule dodaylightcycle false","gamerule falldamage true","weather clear","gamerule domobspawning false","difficulty peaceful","say w","say w","say w","say w"]
for nm,k,n,j in cases:
    cmds+=case(nm,k,n,j)
cmds+=["say w","say w","say ALLEND"]
print("|".join(cmds))
