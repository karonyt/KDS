#!/usr/bin/env python3
"""壊したときに落ちる物（シュルカー・チェスト・樽・壺・巣・かまど類）を BDS 1.26.70.3 と比べる（12/13）。

    python3 tools/use-cmp/shulkerdrop.py plain 30 14 > s-bds.txt   # 名前なし（setblock + replaceitem block）
    python3 tools/use-cmp/shulkerdrop.py named 30 14 > n-bds.txt   # 名前つき（structure load karo:named。shulkerdrop.py mcstructure で作る）
    python3 tools/use-cmp/shulkerdrop.py mcstructure named.mcstructure
      → KARO_CMDS_FILE=… KARO_CMD_GAP=300 KARO_DROP_NBT=1 KARO_NBT_TYPES=1 gt-join-2670 … cmd > 記録
    python3 tools/use-cmp/shulkerdrop.py sum <記録>     # 件ごとに落ちた物（id・数・NBT）
- named.mcstructure は BDS なら行動パックの structures/karo/、KDS ならワールドの structures/karo/ に置く。
- gt-join-2670 に足したもの: `!break <ホットバー> <tick 数> x y z [面]`（0 = クリエイティブ: StartBreak→PredictDestroyBlock。
  26.70 の BDS は PlayerAuthInput の CreativePlayerDestroyBlock を違反として切る）・KARO_DROP_NBT=1（AddItemActor の NBT）・
  PacketViolationWarning の表示。
BDS 1.26.70.3 で測ったこと（KDS master 61530b3 との差は fix-creative-shulker-drop で直した）:
- クリエイティブ: 中身ありのシュルカー → 中身ごと（Items・名前 display.Name）のシュルカーが 1 つ。空のシュルカー・空のチェスト・空の巣・壺 → 何も落ちない。
  チェスト・樽・かまど・ホッパー・ディスペンサー・醸造台 → 中身だけばらまく（ブロックは落ちない）。ハチ入りの巣 → Occupants つきの巣。
- サバイバル: 空のシュルカーも Items:[] つき。名前つきのチェスト・樽・シュルカーは display.Name つき。ハチ入りの巣はシルクタッチだけ Occupants つき。
"""
import re, struct, sys
GEN_PLAIN = r"""
import sys
na, nw = int(sys.argv[1]), int(sys.argv[2])
X=300
def W(n): return ["say w"]*n
cases=[
 ("shulker_full","purple_shulker_box",["slot.container 0 diamond 5","slot.container 1 dirt 64"],1),
 ("shulker_empty","purple_shulker_box",[],1),
 ("undyed_full","undyed_shulker_box",["slot.container 3 apple 2"],1),
 ("chest_full","chest",["slot.container 0 diamond 5","slot.container 5 dirt 64"],2),
 ("chest_empty","chest",[],2),
 ("barrel_full","barrel",["slot.container 0 diamond 5"],2),
 ("pot_full","decorated_pot",["slot.container 0 diamond 5"],1),
 ("hive_empty","beehive",[],2),
 ("furnace_full","furnace",["slot.container 0 iron_ore 3"],1),
 ("hopper_full","hopper",["slot.container 0 diamond 2"],1),
 ("dispenser_full","dispenser",["slot.container 0 arrow 7"],1),
 ("brewing_full","brewing_stand",["slot.container 3 blaze_powder 2"],1),
]
c=["say a"]*na+["weather clear","gamerule dodaylightcycle false","time set 6000","gamerule randomtickspeed 0","gamerule domobspawning false","gamerule dotiledrops true","gamerule doentitydrops true","clear @s",f"tp @s {X}.5 121 2.5"]+W(nw)
fl=[f"fill {X-4} 119 -4 {X+40} 119 5 stone",f"fill {X-4} 120 -4 {X+40} 125 5 air"]
c+=fl+W(10)+fl+W(2)
for mode in ["creative","survival"]:
    c+=[f"gamemode {mode}","clear @s","replaceitem entity @s slot.hotbar 1 netherite_pickaxe","replaceitem entity @s slot.hotbar 2 netherite_axe"]+W(2)
    for i,(nm,blk,items,tool) in enumerate(cases):
        x=X+3*i
        c+=["kill @e[type=item]",f"tp @s {x}.5 120 2.5",f"!at {x}.5 121.62 2.5",f"setblock {x} 120 0 {blk}"]+[f"replaceitem block {x} 120 0 {s}" for s in items]+W(2)
        c+=[f"say CASE_{mode}_{nm}", f"!break {0 if mode=='creative' else tool} {0 if mode=='creative' else 30} {x} 120 0 3"]+W(4)+["say END",f"setblock {x} 120 0 air"]
# bees
c+=["gamemode creative","kill @e[type=item]",f"tp @s {X}.5 120 2.5",f"setblock {X} 120 0 beehive",f"summon bee {X}.5 121 1.5","weather rain"]+W(40 if na>10 else 40)
c+=["say CASE_creative_hive_bee",f"!break 0 0 {X} 120 0 3"]+W(6)+["say END","kill @e[type=bee]","weather clear"]
print("|".join(c+W(3)+["say END"]))
"""
GEN_NAMED = r"""
import sys
na, nw = int(sys.argv[1]), int(sys.argv[2])
X=400
def W(n): return ["say w"]*n
names=["chest","shulker","emptyshulker","barrel","hive"]
tools=[2,1,1,2,2]
c=["say a"]*na+["weather clear","gamerule dodaylightcycle false","time set 6000","gamerule domobspawning false","gamerule dotiledrops true","clear @s",f"tp @s {X}.5 121 2.5"]+W(nw)
fl=[f"fill {X-4} 119 -4 {X+20} 119 5 stone",f"fill {X-4} 120 -4 {X+20} 125 5 air"]
c+=fl+W(10)+fl+W(2)
c+=["replaceitem entity @s slot.hotbar 1 netherite_pickaxe","replaceitem entity @s slot.hotbar 2 netherite_axe","replaceitem entity @s slot.hotbar 3 netherite_axe"]
# 3 番に シルクタッチ
c+=["gamemode survival",f"setblock {X-2} 120 -2 dirt",f"!at {X-2}.5 121.62 0.5",f"!break 3 1 {X-2} 120 -2 3","enchant @s silk_touch 1","gamemode creative"]+W(2)
for mode,silk in [("creative",False),("survival",False),("survivalsilk",True)]:
    c+=["kill @e[type=item]","kill @e[type=bee]",f"structure load karo:named {X} 120 0"]+W(3)
    c+=[f"gamemode {'creative' if mode=='creative' else 'survival'}"]
    for i,nm in enumerate(names):
        if silk and nm not in ("hive","chest"): continue
        x=X+3*i
        tool=3 if silk else tools[i]
        c+=["kill @e[type=item]",f"tp @s {x}.5 120 2.5",f"!at {x}.5 121.62 2.5"]+W(2)
        c+=[f"say CASE_{mode}_named_{nm}", f"!break {0 if mode=='creative' else tool} {0 if mode=='creative' else 30} {x} 120 0 3"]+W(5)+["say END"]
    c+=["gamemode creative",f"fill {X} 120 0 {X+14} 120 0 air"]+W(2)
print("|".join(c+W(3)+["say END"]))
"""
MK = r"""
import struct
def s(x): b=x.encode(); return struct.pack('<H',len(b))+b
class B(int):pass
class Sh(int):pass
class I(int):pass
def tag(v):
    if isinstance(v,B): return 1,struct.pack('<b',v)
    if isinstance(v,Sh): return 2,struct.pack('<h',v)
    if isinstance(v,int): return 3,struct.pack('<i',v)
    if isinstance(v,str): return 8,s(v)
    if isinstance(v,dict):
        o=b''
        for k,x in v.items():
            t,p=tag(x); o+=bytes([t])+s(k)+p
        return 10,o+b'\0'
    if isinstance(v,list):
        if not v: return 9,bytes([10])+struct.pack('<i',0)
        ts=[tag(x) for x in v]
        return 9,bytes([ts[0][0]])+struct.pack('<i',len(v))+b''.join(p for _,p in ts)
VER=18168865
def it(slot,name,n): return {"Count":B(n),"Damage":Sh(0),"Name":"minecraft:"+name,"Slot":B(slot),"WasPickedUp":B(0)}
blocks=[
 ({"name":"minecraft:chest","states":{"minecraft:cardinal_direction":"north"},"version":VER},{"id":"Chest","CustomName":"NamedChest","Items":[it(0,"diamond",5)],"Findable":B(0),"isMovable":B(1)}),
 ({"name":"minecraft:purple_shulker_box","states":{"facing_direction":1},"version":VER},{"id":"ShulkerBox","CustomName":"NamedShulker","Items":[it(0,"diamond",5)],"facing":B(1),"Findable":B(0),"isMovable":B(1)}),
 ({"name":"minecraft:purple_shulker_box","states":{"facing_direction":1},"version":VER},{"id":"ShulkerBox","CustomName":"NamedEmptyShulker","Items":[],"facing":B(1),"Findable":B(0),"isMovable":B(1)}),
 ({"name":"minecraft:barrel","states":{"facing_direction":1,"open_bit":B(0)},"version":VER},{"id":"Barrel","CustomName":"NamedBarrel","Items":[],"Findable":B(0),"isMovable":B(1)}),
 ({"name":"minecraft:beehive","states":{"direction":0,"honey_level":0},"version":VER},{"id":"Beehive","ShouldSpawnBees":B(0),"Occupants":[{"ActorIdentifier":"minecraft:bee<>","SaveData":{"identifier":"minecraft:bee","definitions":["+minecraft:bee","+bee_adult","+track_attacker","+shelter_detection","+take_nearest_target","+default_sound","+normal_attack"],"Health":10},"TicksLeftToStay":I(600)}],"isMovable":B(1)}),
]
n=len(blocks)
# 間を 2 マスあける: x = 0,3,6,...
size=[3*n-2,1,1]
idx=[-1]*(size[0]); 
pal=[]; pos={}
for i,(b,be) in enumerate(blocks):
    x=3*i; idx[x]=i; pal.append(b); pos[str(x)]={"block_entity_data":dict(be,x=0,y=0,z=0)}
# air for the gaps
pal.append({"name":"minecraft:air","states":{},"version":VER})
idx=[i if i>=0 else n for i in idx]
root={"format_version":1,"size":size,"structure_world_origin":[0,0,0],"structure":{"block_indices":[idx,[-1]*size[0]],"entities":[],"palette":{"default":{"block_palette":pal,"block_position_data":pos}}}}
t,p=tag(root)
open('named.mcstructure','wb').write(bytes([10])+s("")+p)
print(size)
"""
SUM = r"""
import sys,re
cur=None;out={}
for l in open(sys.argv[1],errors='replace'):
    m=re.search(r'> say (CASE_\S+)',l)
    if m: cur=m.group(1); out.setdefault(cur,[]); continue
    if '> say END' in l: cur=None
    m=re.search(r'物が出た: id=(-?\d+) meta=(\d+) 数=(\d+) \[[^\]]*\] nbt=(.*)',l)
    if m and cur:
        nbt=m.group(4).strip()
        nbt=re.sub(r'SaveData:map\[.*','SaveData:…',nbt)
        nbt=re.sub(r' version:\d+','',nbt)
        out[cur].append(f"id={m.group(1)} x{m.group(3)} {nbt[:200]}")
    if 'ブロックエンティティ' in l and cur and 'Occupants' in l: out[cur].append('BE '+l[:150])
    if 'AddActor' in l and cur: pass
for k,v in out.items():
    print(k, '|', '; '.join(sorted(v)) if v else '(なし)')
"""
if __name__ == "__main__":
    k = sys.argv[1]
    src = {"plain": GEN_PLAIN, "named": GEN_NAMED, "mcstructure": MK, "sum": SUM}[k]
    sys.argv = [sys.argv[0]] + sys.argv[2:]
    if k == "mcstructure":
        src = src.replace("open('named.mcstructure','wb')", "open(sys.argv[1] if len(sys.argv) > 1 else 'named.mcstructure','wb')")
    exec(compile(src, k, "exec"), {"__name__": "__main__", "sys": sys})
