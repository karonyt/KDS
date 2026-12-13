#!/usr/bin/env python3
# 触れると痛いブロック（サボテン・ウィザーローズ・スイートベリー）を足元・顔の高さ・横で、止まって 4 秒・左右に 0.1 ずつ動いて 4 秒。
# 使い方: KARO_PROBE="$(python3 contact.py gen)" gtjoin <URL> Cat 170 probe > x.log ; python3 contact.py sum x.log
# （gtjoin の probe は fix-farmoff-run/gtj。!jit・効果（MobEffect）の表示を足した版）
import sys
if len(sys.argv) > 1 and sys.argv[1] == "sum":
    import sys,re,collections
    for f in sys.argv[2:]:
        print("==",f); cur=None; r=collections.OrderedDict()
        for l in open(f,encoding='utf-8',errors='replace'):
            m=re.match(r'PR\s+([\d.]+) ==== (.*)',l)
            if m:
                cur=m.group(2).strip(); t0=float(m.group(1))
                if cur not in ("休み","終わり"): r[cur]={"hurt":[], "hp":[], "eff":[]}
                continue
            if cur not in r: continue
            m=re.match(r'PR\s+([\d.]+) \[.*?\] 出来事 2 ',l)
            if m: r[cur]["hurt"].append(round(float(m.group(1))-t0,2))
            m=re.match(r'PR\s+[\d.]+ \[.*?\] 体力 ([\d.]+)',l)
            if m: r[cur]["hp"].append(float(m.group(1)))
            m=re.match(r'PR\s+[\d.]+ \[.*?\] 効果 (.*)',l)
            if m: r[cur]["eff"].append(m.group(1))
        for k,v in r.items():
            print(f"{k:28s} 傷{len(v['hurt'])} 時刻{v['hurt'][:6]} 体力{v['hp'][:8]} 効果{v['eff'][:2]}")
    sys.exit()
import sys
Y=100; Z=480
out=["/gamemode survival @s","/time set noon","/weather clear","/gamerule doweathercycle false","/gamerule falldamage false","/difficulty normal","/gamerule naturalregeneration false"]
S=[]
def sc(name, blocks, feet=(0.5,0.5), ms=4000):
    i=len(S); x=300+8*i
    c=[f"/tp @s {x} {Y+20} {Z+6}", f"!pos {x+0.5} {Y+20} {Z+6.5}", "/effect @s clear", "/effect @s instant_health 1 10", "!wait 1200",
       f"/fill {x-3} {Y-1} {Z-3} {x+3} {Y-1} {Z+3} dirt", f"/fill {x-3} {Y} {Z-3} {x+3} {Y+3} {Z+3} air"]
    for (dx,dy,dz),b in blocks:
        c.append(f"/setblock {x+dx} {Y+dy} {Z+dz} {b}")
    c+=["!wait 500", f"!say {name} 止", f"/tp @s {x+feet[0]} {Y} {Z+feet[1]}", f"!pos {x+feet[0]} {Y} {Z+feet[1]}", f"!wait {ms}",
        f"!say {name} 動", f"!jit {ms}", "!say 休み", f"/scriptevent oh:wl {x} {Y} {Z}", f"/scriptevent oh:wl {x} {Y+1} {Z}"]
    S.append(c)
sc("C1 サボテン足元", [((0,-1,0),"sand"),((0,0,0),"cactus")])
sc("C2 サボテン顔(宙)", [((0,1,0),"cactus")])
sc("C3 サボテン横(足元・端で触れる)", [((1,-1,0),"sand"),((1,0,0),"cactus")], feet=(0.75,0.5))
sc("C4 サボテン横(顔・端で触れる)", [((1,0,0),"sand"),((1,1,0),"cactus")], feet=(0.75,0.5))
sc("C5 サボテン横(顔だけ・宙・端)", [((1,1,0),"cactus")], feet=(0.75,0.5))
sc("C6 サボテン横 0.1 離れる", [((1,-1,0),"sand"),((1,0,0),"cactus")], feet=(0.6,0.5))
sc("R1 ウィザーローズ足元", [((0,0,0),"wither_rose")])
sc("R2 ウィザーローズ顔(宙)", [((0,1,0),"wither_rose")])
sc("R3 ウィザーローズ横(足元・端)", [((1,0,0),"wither_rose")], feet=(0.75,0.5))
sc("R4 ウィザーローズ横 0.1 離れる", [((1,0,0),"wither_rose")], feet=(0.6,0.5))
sc("B0 ベリー0足元", [((0,0,0),'sweet_berry_bush ["growth"=0]')])
sc("B1 ベリー1足元", [((0,0,0),'sweet_berry_bush ["growth"=1]')])
sc("B3 ベリー3足元", [((0,0,0),'sweet_berry_bush ["growth"=3]')])
sc("B3f ベリー3顔(宙)", [((0,1,0),'sweet_berry_bush ["growth"=3]')])
sc("B3s ベリー3横(足元・端)", [((1,0,0),'sweet_berry_bush ["growth"=3]')], feet=(0.75,0.5))
sel=sys.argv[2:]
print("|".join(out+[l for i,c in enumerate(S) if not sel or str(i) in sel for l in c]+["!say 終わり"]))
