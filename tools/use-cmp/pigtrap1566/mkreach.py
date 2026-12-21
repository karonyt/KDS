# BDS/KDS 共通: 資源2 の処理層のトライデント（2501.498 71.18 -3221.85）の近くに、ゾンビピグリンを 1 体ずつ決めた位置に置き、
# トラップドアの時計を 3 秒動かして傷を受けるかを見る（#1566）
import sys
out=sys.argv[1]
L=['gamemode c','tp @s 2503.5 72 -3217.5','tickingarea add 2490 0 -3240 2540 0 -3200 pl',
   'kill @e[type=zombie_pigman]','fill 2500 65 -3226 2504 70 -3223 air','fill 2500 71 -3226 2504 71 -3223 air']
floors=[('stone',69,69.0),('snow',69,69.125),('slab',68,68.5),('stone',68,68.0)]
zs=[-3222.3,-3222.5,-3222.7,-3222.9,-3223.1]
for kind,y,yf in floors:
    L.append('fill 2500 65 -3226 2504 70 -3223 air')
    if kind=='stone': L.append(f'fill 2501 {y-1} -3225 2501 {y-1} -3223 stone')
    if kind=='snow': L+= [f'fill 2501 {y-1} -3225 2501 {y-1} -3223 stone', f'fill 2501 {y} -3225 2501 {y} -3223 snow_layer ["height"=0]']
    if kind=='slab': L.append(f'fill 2501 {y} -3225 2501 {y} -3223 stone_block_slab ["minecraft:vertical_half"="bottom"]')
    for z in zs:
        L+=['kill @e[type=zombie_pigman]', f'say 試し 床={yf} z={z}', f'summon zombie_pigman 2501.5 {yf} {z}', f'effect @e[type=zombie_pigman,x=2501,y=66,z=-3226,dx=2,dy=6,dz=4] slowness 30 255 true',
            'setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=true]',
            'testfor @e[type=zombie_pigman,x=2501,y=66,z=-3226,dx=2,dy=6,dz=4]','testfor @e[type=zombie_pigman,x=2501,y=66,z=-3226,dx=2,dy=6,dz=4]',
            'setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=false]','testfor @e[type=zombie_pigman,x=2501,y=66,z=-3226,dx=2,dy=6,dz=4]']
open(out,'w').write('|'.join(L))
print(len(L))
