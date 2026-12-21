#!/usr/bin/env python3
# genwall2.py bds|kds  塀の上に置く物（setblock）と、構造物・clone の鉄格子
import sys,re
kind=sys.argv[1]
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','gamemode creative','tp @s 0.5 100 4.5']+['say w']*(14 if kind=='bds' else 4)
Y=100; X=[0]
# KDS の cmd の人は初めの所から 8 チャンク（x 128 まで）しか届かないので、kds では x 136 から先を 256 引いた所に置く（比べるときは +256）
def scen(name, steps, step=4):
    x=X[0]
    if kind=='kds' and x>=136: x-=256
    c.extend([f'tp @s {x+1}.5 {Y} 6.5']+['say w']*(1 if kind=='bds' else 8)+[f'fill {x-1} {Y-1} -3 {x+3} {Y-1} 3 stone',f'fill {x-1} {Y} -3 {x+3} {Y+6} 3 air','say w',f'say CASE_{name}_x{x}'])
    for s in steps: c.append(s.format(x=x,x1=x+1,x2=x+2,x3=x+3,y=Y,y1=Y+1,y2=Y+2,yb=Y-1))
    c.extend(['say w']); X[0]+=step
line=['setblock {x} {y} 0 cobblestone_wall','setblock {x1} {y} 0 cobblestone_wall','setblock {x2} {y} 0 cobblestone_wall']
tops=['stone','stone_pressure_plate','heavy_weighted_pressure_plate','wooden_pressure_plate','white_carpet','moss_carpet','smooth_stone_slab','smooth_stone_slab ["minecraft:vertical_half"="top"]','oak_stairs','oak_stairs ["upside_down_bit"=true]','chest','ender_chest','torch','lantern','soul_lantern','oak_fence','glass_pane','iron_bars','iron_chain','end_rod','lightning_rod','flower_pot','standing_sign','trapdoor','trapdoor ["open_bit"=true]','stone_button ["facing_direction"=1]','lever ["lever_direction"="up_north_south"]','rail','redstone_wire','snow_layer','daylight_detector','hopper','cake','candle','sea_pickle','scaffolding','oak_leaves','anvil','enchanting_table','campfire','stonecutter_block','grindstone','bell','composter','cauldron','brewing_stand','glass','bamboo','cobblestone_wall','frame ["facing_direction"=1]','oak_hanging_sign','skeleton_skull ["facing_direction"=1]','pointed_dripstone']
for t in tops:
    nm=re.sub(r'[^a-z0-9]+','_',t).strip('_')
    scen('top_'+nm, line+['say w','setblock {x1} {y1} 0 '+t])
# 上に物を置いてから線（置いた順の逆）
scen('top_first_stone',['setblock {x1} {y1} 0 stone','say w']+line)
# 鉄格子: 構造物・clone
scen('bars_struct',['setblock {x} {y} 0 iron_bars','structure save wzb1 {x} {y} 0 {x} {y} 0 disk','setblock {x2} {y} 0 iron_bars','say w','structure load wzb1 {x1} {y} 0'],step=4)
scen('bars_struct_line',['fill {x} {y} 0 {x2} {y} 0 iron_bars','structure save wzb2 {x} {y} 0 {x2} {y} 0 disk','fill {x} {y} 0 {x2} {y} 0 air','setblock {x} {y} 1 iron_bars','say w','structure load wzb2 {x} {y} 0'],step=4)
scen('bars_clone',['setblock {x} {y} -2 iron_bars','setblock {x2} {y} 0 iron_bars','say w','clone {x} {y} -2 {x} {y} -2 {x1} {y} 0'],step=4)
scen('wall_struct_ontop',['fill {x} {y} 0 {x2} {y} 0 cobblestone_wall','setblock {x} {y} -2 cobblestone_wall','structure save wzw1 {x} {y} -2 {x} {y} -2 disk','say w','structure load wzw1 {x1} {y1} 0'],step=4)
c.append('say END')
print('|'.join(c))
