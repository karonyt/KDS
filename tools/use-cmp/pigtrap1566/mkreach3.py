# 空気の列（床の高さ・天井のガラスの有無・遅さの有無）で、1 体のゾンビピグリンが処理層のトライデントに倒されるか（#1566）
import sys
out=sys.argv[1]
L=['gamemode c','tp @s 2503.5 72 -3217.5','tickingarea add 2490 0 -3240 2540 0 -3200 pl','kill @e[type=zombie_pigman]',
   'fill 2501 66 -3223 2501 70 -3223 air','fill 2501 67 -3226 2501 70 -3224 air']
sel='@e[type=zombie_pigman,x=2501,y=64,z=-3229,dx=0,dy=8,dz=8]'
def trial(name, setup, sx, sy, sz, slow, secs=4):
    global L
    L+=['kill @e[type=zombie_pigman]']+setup+[f'say 試し {name}', f'summon zombie_pigman {sx} {sy} {sz}']
    if slow: L.append(f'effect {sel} slowness 30 255 true')
    L+=['testfor '+sel, 'setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=true]']+['testfor '+sel]*secs+['setblock 2504 72 -3218 lever ["lever_direction"="up_north_south","open_bit"=false]','testfor '+sel]
F69=['fill 2501 68 -3226 2501 68 -3223 stone','fill 2501 69 -3226 2501 69 -3223 air']
F68=['fill 2501 67 -3226 2501 67 -3223 stone','fill 2501 68 -3226 2501 69 -3223 air']
CEIL=['fill 2501 71 -3226 2501 71 -3223 glass']; NOCEIL=['fill 2501 71 -3226 2501 71 -3223 air']
trial('天井あり 床69 南 遅さ', CEIL+F69, 2501.5, 69.0, -3222.3, True)
trial('天井あり 床69 北 遅さ', CEIL+F69, 2501.5, 69.0, -3222.7, True)
trial('天井あり 床69 北 動く', CEIL+F69, 2501.5, 69.0, -3222.7, False)
trial('天井あり 床69 奥 動く', CEIL+F69, 2501.5, 69.0, -3225.5, False, 8)
trial('天井あり 床68 南 動く', CEIL+F68, 2501.5, 68.0, -3222.3, False, 6)
trial('天井あり 床68 南 遅さ', CEIL+F68, 2501.5, 68.0, -3222.3, True)
trial('天井なし 床69 南 動く', NOCEIL+F69, 2501.5, 69.0, -3222.3, False)
trial('天井なし 床69 南 遅さ', NOCEIL+F69, 2501.5, 69.0, -3222.3, True)
open(out,'w').write('|'.join(L)); print(len(L))
