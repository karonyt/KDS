# 資源2 の処理層（形はそのまま）で、1 体だけのゾンビピグリンが傷を受けるか（泡の柱・ただの水・空気・遅さの有無）
import sys
out=sys.argv[1]
L=['gamemode c','tp @s 2503.5 72 -3217.5','tickingarea add 2490 0 -3240 2540 0 -3200 pl','kill @e[type=zombie_pigman]']
sel='@e[type=zombie_pigman,x=2501,y=64,z=-3229,dx=0,dy=8,dz=8]'
def trial(name, setup, sx, sy, sz, slow, secs=4):
    global L
    L+=['kill @e[type=zombie_pigman]']+setup+[f'say 試し {name}', f'summon zombie_pigman {sx} {sy} {sz}']
    if slow: L.append(f'effect {sel} slowness 30 255 true')
    L+=['testfor '+sel, 'setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=true]']+['testfor '+sel]*secs+['setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=false]','testfor '+sel]
trial('泡 上から 遅さなし', [], 2501.5, 69.1, -3222.5, False)
trial('泡 上から 遅さ', [], 2501.5, 69.1, -3222.5, True)
trial('泡 下から', [], 2501.5, 67.0, -3226.5, False, 8)
trial('泡 北の端', [], 2501.5, 69.1, -3222.7, True)
trial('泡 南の端', [], 2501.5, 69.1, -3222.3, True)
trial('ただの水', ['fill 2501 66 -3223 2501 66 -3223 stone','fill 2501 67 -3223 2501 70 -3223 water'], 2501.5, 69.1, -3222.5, False)
trial('空気 床69 南の端 動く', ['fill 2501 66 -3223 2501 70 -3223 air','fill 2501 68 -3223 2501 68 -3223 stone'], 2501.5, 69.0, -3222.3, False)
open(out,'w').write('|'.join(L)); print(len(L))
