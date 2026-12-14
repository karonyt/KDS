#!/usr/bin/env python3
# 寝る村人（12/14）: ベッド 4 向き × 村人 1 → 夜 → 眠る → 最後の村人をクリック → 朝。使い方: vsleep.py <say a の数> <夜の say w の数> [walls] → KARO_CMDS
# 流すときは KARO_SHOW_META=1 KARO_SHOW_YAW=1 KARO_SHOW_DATA=1 KARO_ENT_FINE=1（gt-join の MoveActor の表示に rid と向きを足した版で測った）
import sys
na=int(sys.argv[1]) if len(sys.argv)>1 else 50
nn=int(sys.argv[2]) if len(sys.argv)>2 else 400
walls=len(sys.argv)>3 and sys.argv[3]=='walls'
c=['say a']*na+['weather clear','gamerule dodaylightcycle true','gamerule domobspawning false','time set 6000','clear @s','gamemode survival','tp @s 12.5 126 -8.5','say w']+['say w']*20
c+=['fill -6 119 -8 32 119 8 stone','fill -6 120 -8 32 126 8 air','kill @e[type=!player]']
for i,d in enumerate(range(4)):
    x=8*i
    if walls:
        c+=[f'fill {x-2} 120 -3 {x+2} 121 3 glass',f'fill {x-1} 120 -2 {x+1} 121 2 air']
    c+=[f'setblock {x} 120 0 bed ["direction"={d}]',f'summon villager {x-0.5} 120 2.5 0 0 minecraft:become_librarian']
c+=['say SETUP']+['say w']*60
c+=['time set 11500','say NIGHT']+['say w']*nn
c+=['say SLEPT','tp @s 24.5 120 -2.5','!at 24.5 121.62 -2.5','say w','say w','say TOUCH','!touch 0 villager']+['say w']*40
c+=['say MORNING','time set 23980']+['say w']*80
c.append('say END')
print('|'.join(c))
