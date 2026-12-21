#!/usr/bin/env python3
# genwall.py bds|kds > cmds  塀・鉄格子・板ガラスのつながり（置く順・上に置く物・setblock/fill）
import sys
kind=sys.argv[1]
P='replaceitem entity @s slot.hotbar'
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','clear @s','gamemode survival','effect @s resistance 900 5 true','tp @s 0.5 100 4.5']+['say w']*(14 if kind=='bds' else 4)
Y=100
X=[0]
def scen(name, steps):
    x=X[0]
    c.extend([f'tp @s {x+1}.5 {Y} 4.5','say w',f'fill {x-2} {Y-1} -4 {x+4} {Y-1} 5 stone',f'fill {x-2} {Y} -4 {x+4} {Y+6} 3 air','say w',f'!at {x+1}.5 {Y+1.62} 4.5',f'{P} 2 cobblestone_wall 64','say w',f'say CASE_{name}_x{x}'])
    for s in steps:
        c.append(s.format(x=x,x1=x+1,x2=x+2,x3=x+3,y=Y,y1=Y+1,y2=Y+2,yb=Y-1))
        if s.startswith('!'): c.append('say w')
    c.extend(['say w','say w'])
    X[0]+=8
def wall(dx,dz,on_y=Y-1,slot=2):
    # (x+dx, on_y+1, dz) に置く: その下のブロックの上の面を押す
    return f'!use {slot} {{x}}+{dx} {on_y} {dz} 1'
def W(dx,dz,y): return f'!use 2 X{dx} {y} {dz} 1'
# !use は数字しか読めないので、あとで式を計算する
steps_col3=[f'!use 2 {{x}} {{yb}} 0 1','!use 2 {x} {y} 0 1','!use 2 {x} {y1} 0 1']
bot3=[f'!use 2 {{x}} {{yb}} 0 1','!use 2 {x1} {yb} 0 1','!use 2 {x2} {yb} 0 1']
top3=['!use 2 {x} {y} 0 1','!use 2 {x1} {y} 0 1','!use 2 {x2} {y} 0 1']
scen('col3',steps_col3)
scen('line2h_botfirst',bot3+top3)
scen('line2h_topset',['setblock {x} {y1} 0 cobblestone_wall','setblock {x1} {y1} 0 cobblestone_wall','setblock {x2} {y1} 0 cobblestone_wall','say w']+bot3)
scen('line_top_mid',bot3+['!use 2 {x1} {y} 0 1'])
scen('line_top_end',bot3+['!use 2 {x} {y} 0 1'])
scen('line_top_mid_then_end',bot3+['!use 2 {x1} {y} 0 1','!use 2 {x} {y} 0 1'])
scen('L_top_corner',['!use 2 {x} {yb} 0 1','!use 2 {x1} {yb} 0 1','!use 2 {x1} {yb} 1 1','!use 2 {x1} {y} 0 1'])
scen('T_top_center',bot3+['!use 2 {x1} {yb} 1 1','!use 2 {x1} {y} 0 1'])
scen('cross_top_center',bot3+['!use 2 {x1} {yb} 1 1','!use 2 {x1} {yb} -1 1','say CHECK','!use 2 {x1} {y} 0 1'])
scen('end_single_top',['!use 2 {x} {yb} 0 1','!use 2 {x1} {yb} 0 1','!use 2 {x1} {y} 0 1'])
# 上に物（真ん中の上に置く。slot 3）
for it in ['stone','smooth_stone_slab','torch','lantern','white_carpet','oak_fence','glass_pane','stone_pressure_plate','iron_bars','oak_trapdoor']:
    scen('ontop_'+it,[f'{P} 3 {it} 64','say w']+bot3+['!use 3 {x1} {y} 0 1'])
# 上の物を後から壊す（石を置いて setblock air）
scen('ontop_stone_removed',[f'{P} 3 stone 64','say w']+bot3+['!use 3 {x1} {y} 0 1','setblock {x1} {y1} 0 air'])
# 2 段の線の上の段を後から 1 つ横へ伸ばす（上の段の形が変わったとき、下が計算し直されるか）
scen('line2h_extend_top',['!use 2 {x} {yb} 0 1','!use 2 {x1} {yb} 0 1','!use 2 {x2} {yb} 0 1','!use 2 {x} {y} 0 1','!use 2 {x1} {y} 0 1','say CHECK','!use 2 {x2} {y} 0 1'])
# setblock だけ（つながりを計算するか）
scen('set_line3',['setblock {x} {y} 0 cobblestone_wall','setblock {x1} {y} 0 cobblestone_wall','setblock {x2} {y} 0 cobblestone_wall'])
scen('fill_line3x2',['fill {x} {y} 0 {x2} {y1} 0 cobblestone_wall'])
# 鉄格子・板ガラス
scen('bars_place3',[f'{P} 3 iron_bars 64','say w','!use 3 {x} {yb} 0 1','!use 3 {x1} {yb} 0 1','!use 3 {x2} {yb} 0 1'])
scen('bars_set3',['setblock {x} {y} 0 iron_bars','setblock {x1} {y} 0 iron_bars','setblock {x2} {y} 0 iron_bars'])
scen('bars_fill3x2',['fill {x} {y} 0 {x2} {y1} 0 iron_bars'])
scen('bars_set_by_stone',['setblock {x} {y} 0 stone','setblock {x1} {y} 0 iron_bars'])
scen('bars_cage',['fill {x} {y} -1 {x2} {y1} 1 iron_bars','fill {x} {y2} -1 {x2} {y2} 1 iron_bars','fill {x1} {y} 0 {x1} {y1} 0 air'])
scen('bars_door',['fill {x} {y} -2 {x} {y2} 2 stone','fill {x} {y} -1 {x} {y1} 1 air','say w','fill {x} {y} -1 {x} {y1} 1 iron_bars replace air'])
scen('pane_fill3',['fill {x} {y} 0 {x2} {y} 0 glass_pane'])
scen('bars_fill_then_air',['fill {x} {y} 0 {x2} {y} 0 iron_bars','setblock {x2} {y} 0 air'])
c.append('say END')
# {x}+n の形を数に
import re
out=[]
for s in c:
    s=re.sub(r'(-?\d+)\+(\d+)',lambda m:str(int(m.group(1))+int(m.group(2))),s)
    out.append(s)
print('|'.join(out))
