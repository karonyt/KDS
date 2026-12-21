#!/usr/bin/env python3
# genzp.py bds|kds  ゾンビピグリンを水の流れの上に置いて、動き（位置）を撮る
import sys
kind=sys.argv[1]
W=lambda n:['say w']*n
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','gamerule mobgriefing false','time set 6000','gamemode creative','difficulty easy','tp @s 0.5 100 30.5']+W(14 if kind=='bds' else 4)
c+=['fill -20 99 -10 60 99 10 stone','fill -20 100 -10 60 104 10 air']+W(8)
def chan(x0,name,deep=False,n=1,still=False):
    z=0
    s=[f'fill {x0-1} 100 -1 {x0+12} 102 -1 glass',f'fill {x0-1} 100 1 {x0+12} 102 1 glass',f'fill {x0-1} 100 0 {x0-1} 102 0 glass',f'fill {x0+12} 100 0 {x0+12} 102 0 glass']
    if deep: s+=[f'fill {x0} 99 0 {x0+11} 99 0 air',f'fill {x0} 98 0 {x0+11} 98 0 stone']
    if still: s+=[f'fill {x0} {98 if False else (99 if deep else 100)} 0 {x0+11} 100 0 water']
    else: s+=[f'setblock {x0} 100 0 flowing_water' if not deep else f'fill {x0} 99 0 {x0} 100 0 flowing_water']
    s+=W(40)+[f'say CASE_{name}_x{x0}']
    for i in range(n): s.append(f'summon zombie_pigman {x0+1.5+i*0.0} 100.2 0.5')
    s+=W(80)
    return s
c+=chan(0,'flow1')
c+=chan(16,'flow5',n=5)
c+=chan(32,'deep_flow',deep=True)
c+=chan(48,'still_deep',deep=True,still=True)
c+=['say END']
print('|'.join(c))
