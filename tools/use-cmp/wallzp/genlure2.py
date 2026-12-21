#!/usr/bin/env python3
# genlure2.py bds|kds  囲いなしのスノーゴーレムとゾンビピグリン・カメの卵
import sys
kind=sys.argv[1]
W=lambda n:['say w']*n
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','gamerule mobgriefing true','time set 6000','gamemode creative','difficulty easy','tp @s 0.5 100 14.5']+W(14 if kind=='bds' else 4)
c+=['fill -20 99 -10 60 99 10 stone','fill -20 100 -10 60 104 10 air']+W(8)
c+=['say CASE_golem_x0','summon snow_golem 6.5 100 0.5','summon zombie_pigman 2.5 100 0.5']+W(100)
c+=['kill @e[type=snow_golem]','kill @e[type=zombie_pigman]']+W(8)
c+=['setblock 36 100 0 turtle_egg','say CASE_egg_x24','summon zombie_pigman 27.5 100 0.5']+W(80)
c+=['say END']
print('|'.join(c))
