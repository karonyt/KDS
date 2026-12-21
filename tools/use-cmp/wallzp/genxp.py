#!/usr/bin/env python3
# genxp.py bds|kds  壁（ガラス 1 枚・2 枚・フルブロック）の向こうの経験値を拾えるか
import sys
kind=sys.argv[1]
W=lambda n:['say w']*n
c=['say a']*30+['weather clear','gamerule dodaylightcycle false','gamerule domobspawning false','time set 6000','gamemode survival','difficulty easy','effect @s resistance 900 5 true','tp @s 0.5 100 30.5']+W(14 if kind=='bds' else 4)
c+=['fill -10 99 -10 80 99 10 stone','fill -10 100 -10 80 104 10 air']+W(8)
def case(name,x0,thick,block,px):
    # 人は x0+px、壁は x0+1 .. x0+thick、ニワトリは壁の向こうの囲い（x0+1+thick）
    s=[f'tp @s {x0+px} 100 0.5']+W(6)+[f'fill {x0-3} 99 -4 {x0+6} 99 4 stone',f'fill {x0-3} 100 -4 {x0+6} 103 4 air','xp -10000L @s',f'fill {x0+1} 100 -3 {x0+thick} 103 3 {block}',f'fill {x0+1+thick} 100 -1 {x0+3+thick} 101 1 glass',f'fill {x0+1+thick} 100 0 {x0+1+thick} 101 0 air',
       f'fill {x0-2} 100 -1 {x0-2} 101 1 glass',f'fill {x0-1} 100 -1 {x0-1} 101 -1 glass',f'fill {x0-1} 100 1 {x0-1} 101 1 glass',f'setblock {x0} 100 -1 glass',f'setblock {x0} 100 1 glass',f'setblock {x0} 101 -1 glass',f'setblock {x0} 101 1 glass',
       f'tp @s {x0+px} 100 0.5']+W(8)+[f'say CASE_{name}_x{x0}']
    for i in range(5): s.append(f'summon chicken {x0+1+thick}.5 100 0.5')
    s+=W(4)+[f'damage @e[type=chicken,x={x0+1+thick}.5,y=100,z=0.5,r=3] 50 entity_attack entity @s']+W(60)+[f'say XPEND_{name}','xp 0 @s']+W(4)
    return s
c+=case('glass1_center',0,1,'glass',0.5)
c+=case('glass1_touch',10,1,'glass',0.69)
c+=case('stone1_touch',20,1,'stone',0.69)
c+=case('glass2_touch',30,2,'glass',0.69)
c+=case('glass1_back05',40,1,'glass',0.0)
c+=case('glass1_back10',50,1,'glass',-0.5)
c+=case('glass1_back03',60,1,'glass',0.2)
c+=['say END']
print('|'.join(c))
