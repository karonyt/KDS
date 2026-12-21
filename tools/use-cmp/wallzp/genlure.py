#!/usr/bin/env python3
# genlure.py bds|kds  スノーゴーレムの雪玉でゾンビピグリンが寄るか・水流の速さ
import sys
kind=sys.argv[1]
W=lambda n:['say w']*n
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','gamerule mobgriefing false','time set 6000','gamemode creative','difficulty easy','tp @s 0.5 100 30.5']+W(14 if kind=='bds' else 4)
c+=['fill -20 99 -10 60 99 10 stone','fill -20 100 -10 60 104 10 air']+W(8)
# ゴーレムは 3x3 のガラスの囲い（上は開ける）の中。ピグリンは 5 離れた所
x0=0
c+=[f'fill {x0+7} 100 -1 {x0+9} 101 1 glass',f'setblock {x0+8} 100 0 air',f'setblock {x0+8} 101 0 air']+W(4)
c+=['say CASE_lure_x0',f'summon snow_golem {x0+8.5} 100 0.5',f'summon zombie_pigman {x0+3.5} 100 0.5']+W(100)
# 流れ（1 段）の速さ
x0=24
c+=[f'fill {x0-1} 100 -1 {x0+12} 102 -1 glass',f'fill {x0-1} 100 1 {x0+12} 102 1 glass',f'fill {x0-1} 100 0 {x0-1} 102 0 glass',f'fill {x0+12} 100 0 {x0+12} 102 0 glass',f'setblock {x0} 100 0 flowing_water']+W(40)
c+=[f'say CASE_flow1_x{x0}',f'summon zombie_pigman {x0+1.5} 100.2 0.5']+W(60)
c+=['say END']
print('|'.join(c))
