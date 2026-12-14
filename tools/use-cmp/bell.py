#!/usr/bin/env python3
# 鐘と村人（12/14）: ベッド 4 つ・村人 4・鐘。夜に眠らせて鳴らす（起きるか）→ 昼に 12 ブロック離して鳴らす（家へ走るか）
import sys
na=int(sys.argv[1]); nn=int(sys.argv[2]) if len(sys.argv)>2 else 400
c=['say a']*na+['weather clear','gamerule dodaylightcycle true','gamerule domobspawning false','time set 6000','clear @s','gamemode survival','tp @s 12.5 126 -8.5','say w']+['say w']*20
c+=['fill -6 119 -8 32 119 20 stone','fill -6 120 -8 32 126 20 air','kill @e[type=!player]']
for d in range(4):
    x=8*d
    c+=[f'setblock {x} 120 0 bed ["direction"={d}]',f'summon villager {x-0.5} 120 2.5 0 0 minecraft:become_librarian']
c+=['setblock 12 120 -6 bell ["attachment"="standing","direction"=0]']
c+=['say SETUP']+['say w']*60
c+=['time set 11500','say NIGHT']+['say w']*nn
c+=['say SLEPT','tp @s 12.5 120 -4.5','!at 12.5 121.62 -4.5','say w','say w','say RING1','!use 0 12 120 -6 3']+['say w']*60
c+=['say DAY','time set 1000']+['say w']*40
c+=['execute as @e[type=villager] at @s run tp @s ~ ~ 14','say w','say w','say w','say w','!at 12.5 121.62 -4.5','say RING2','!use 0 12 120 -6 3']+['say w']*120
c.append('say END')
print('|'.join(c))
