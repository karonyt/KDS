#!/usr/bin/env python3
# 無職の村人 N 人を柵の中に並べ、職業ブロックを置く→待つ→壊す を R 回
import sys,os
na=int(sys.argv[1]); nn=int(sys.argv[2]); R=int(sys.argv[3]); WAIT=int(sys.argv[4]); BED=sys.argv[5]=='bed'
c=['say a']*na+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 3000','clear @s','gamemode survival','tp @s 12.5 -55 -8.5','say w']+['say w']*20
c+=['fill -10 -61 -10 12 -61 10 stone','fill -10 -60 -10 12 -57 10 air','kill @e[type=!player]']
c+=['fill -4 -60 -4 9 -58 4 glass','fill -3 -60 -3 8 -59 3 air','setblock 1 -60 -4 wooden_door ["direction"=1,"upper_block_bit"=false]','setblock 1 -59 -4 wooden_door ["direction"=1,"upper_block_bit"=true]']
spots=[(2.5,0.5),(3.5,-1.5),(4.5,1.5),(5.5,-0.5),(6.5,0.5)][:nn]
if BED:
    for x,z in spots:
        c.append(f'setblock {int(x)} -60 {int(z)+2 if z>=0 else int(z)-2} bed ["direction"=0]')
import os
if os.environ.get('REV'): spots=spots[::-1]
for x,z in spots:
    c.append(f'summon villager {x} -60 {z} 0 0 minecraft:become_unskilled')
c+=['tp @s 0.5 -60 -5.5','say w','!at 0.5 -58.38 -5.5','say w','say SETUP']+['say w']*40
for r in range(R):
    c+=[f'say ROUND {r}','replaceitem entity @s slot.hotbar 0 composter 1','say w']+(['setblock 0 -60 0 composter'] if os.environ.get('PLACE')=='cmd' else ['!use 0 0 -61 0 1'])+['say w']*WAIT+['say BREAK','setblock 0 -60 0 air destroy']+['say w']*(WAIT//4)
c.append('say END')
print('|'.join(c))
