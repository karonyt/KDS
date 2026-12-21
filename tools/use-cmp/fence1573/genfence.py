#!/usr/bin/env python3
# genfence.py bds|kds > cmds  柵のつながり: 隣（西・北）にトラップドア（閉じ・開き 4 向き・上下）・ドア・柵のゲートなどを置いてから柵を手で置く（#1573）
import sys,re
kind=sys.argv[1]
P='replaceitem entity @s slot.hotbar'
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','clear @s','gamemode survival','effect @s resistance 900 5 true','tp @s 0.5 100 4.5']+['say w']*(14 if kind=='bds' else 4)
Y=100
X=[0]
ITEM=['dark_oak_fence']
def scen(name, steps):
    i=X[0]; x=(i%10)*8-40; z=(i//10)*12-40
    c.extend([f'tp @s {x}.5 {Y} {z+4}.5','say w',f'fill {x-3} {Y-1} {z-4} {x+3} {Y-1} {z+5} stone',f'fill {x-3} {Y} {z-4} {x+3} {Y+4} {z+3} air','say w',f'!at {x}.5 {Y+1.62} {z+4}.5',f'{P} 2 {ITEM[0]} 64','say w',f'say CASE_{name}_x{x}_z{z}'])
    for s in steps:
        s=s.replace(' 0 ',' {z} ').replace(' -1 ',' {zn} ')
        c.append(s.format(x=x,xw=x-1,xe=x+1,y=Y,y1=Y+1,yb=Y-1,z=z,zn=z-1))
        if s.startswith('!'): c.append('say w')
    c.extend(['say w','say w'])
    X[0]+=1
FENCE='!use 2 {x} {yb} 0 1'
def st(d):
    return '['+','.join(f'"{k}"={v}' for k,v in d.items())+']'
nb=[]
for wood in ['dark_oak_trapdoor','spruce_trapdoor','iron_trapdoor']:
    for ud in ['false','true']:
        nb.append((f'{wood}_closed_ud{ud}', wood, {'direction':0,'open_bit':'false','upside_down_bit':ud}))
    for d in range(4):
        nb.append((f'{wood}_open_d{d}', wood, {'direction':d,'open_bit':'true','upside_down_bit':'false'}))
for d in range(4):
    nb.append((f'door_d{d}', 'dark_oak_door', {'direction':d,'door_hinge_bit':'false','open_bit':'false','upper_block_bit':'false'}))
    nb.append((f'door_open_d{d}', 'dark_oak_door', {'direction':d,'door_hinge_bit':'false','open_bit':'true','upper_block_bit':'false'}))
for f in ['north','east']:
    nb.append((f'gate_{f}', 'dark_oak_fence_gate', {'minecraft:cardinal_direction':f'"{f}"','in_wall_bit':'false','open_bit':'false'}))
for n in ['stone','oak_fence','nether_brick_fence','glass_pane','cobblestone_wall','oak_slab','oak_stairs']:
    nb.append((n, n, {}))
for name,blk,s in nb:
    ss=st(s).replace('""','"') if s else ''
    # 西に置いてから柵
    scen('W_'+name,[f'setblock {{xw}} {{y}} 0 {blk} {ss}'.replace('{','{{').replace('}','}}').replace('{{xw}}','{xw}').replace('{{y}}','{y}'),'say w',FENCE])
    # 北に置いてから柵
    scen('N_'+name,[f'setblock {{x}} {{y}} -1 {blk} {ss}'.replace('{','{{').replace('}','}}').replace('{{x}}','{x}').replace('{{y}}','{y}'),'say w',FENCE])
# 報告の形: 柵の西に開いた西寄り（direction 0）・東に開いた東寄り（direction 1）のトウヒのトラップドア、柵を 3 段
scen('ticket1573',['setblock {xw} {y} 0 spruce_trapdoor ["direction"=0,"open_bit"=true]','setblock {xw} {y1} 0 spruce_trapdoor ["direction"=0,"open_bit"=true]',
    'setblock {xe} {y} 0 spruce_trapdoor ["direction"=1,"open_bit"=true]','setblock {xe} {y1} 0 spruce_trapdoor ["direction"=1,"open_bit"=true]','say w',FENCE,'!use 2 {x} {y} 0 1'])
# 柵のあとからトラップドアを開け閉め（setblock で変える）
scen('after_open_d1',[FENCE,'setblock {xw} {y} 0 spruce_trapdoor ["direction"=1,"open_bit"=false]','say w','setblock {xw} {y} 0 spruce_trapdoor ["direction"=1,"open_bit"=true]','say w'])
# 塀・板ガラスも同じ隣で（固い面を直すと塀・板ガラスにも効くので）
sub=[n for n in nb if n[0] in ('spruce_trapdoor_open_d0','spruce_trapdoor_open_d1','spruce_trapdoor_closed_udfalse','iron_trapdoor_open_d1','iron_trapdoor_open_d0','door_open_d1','door_d1','gate_north','gate_east')]
for item in ['cobblestone_wall','glass_pane']:
    ITEM[0]=item
    for name,blk,s in sub:
        ss=st(s) if s else ''
        scen(f'{item}_W_'+name,[f'setblock {{{{xw}}}} {{{{y}}}} 0 {blk} {ss}'.replace('{{{{','{').replace('}}}}','}').replace('{"','{{"') if False else 'setblock {xw} {y} 0 '+blk+' '+ss.replace('{','{{').replace('}','}}'),'say w',FENCE])
c.append('say END')
out=[]
for s in c:
    s=re.sub(r'(-?\d+)\+(\d+)',lambda m:str(int(m.group(1))+int(m.group(2))),s)
    out.append(s)
print('|'.join(out))
