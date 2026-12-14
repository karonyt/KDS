#!/usr/bin/env python3
# 使い方: gen.py <cases> <x0> <前置きの say a の数> <待ちの say w の数> — KARO_CMDS を標準出力へ
import sys
cases=[l.strip() for l in open(sys.argv[1]) if l.strip() and not l.startswith('#')]
x0=int(sys.argv[2]); na=int(sys.argv[3]); nw=int(sys.argv[4])
n=len(cases); xc=x0+n
P='replaceitem entity @s slot.hotbar'
c=['say a']*na+['weather clear','gamerule dodaylightcycle false','time set 6000','clear @s','gamemode survival',f'tp @s {xc}.5 120 1.5']+['say w']*nw
c+=[f'fill {x0-3} 119 -3 {x0+2*n+3} 119 5 stone',f'fill {x0-3} 120 -3 {x0+2*n+3} 126 5 air',f'tp @s {xc}.5 120 1.5']
for i,l in enumerate(cases):
    name,setup,item,dy,face=[t.strip() for t in l.split(';')]
    # 準備が「=」なら、前の件と同じ列をそのまま使う（同じブロックに続けて使う）
    if setup=='=':
        x=px
    else:
        x=x0+2*i; px=x
        c+=[s.replace('{x-1}',str(x-1)).replace('{x+1}',str(x+1)).replace('{x}',str(x)) for s in setup.split('|')]
    slot=3
    if item!='-':
        c.append(f'{P} 2 {item}'); slot=2
    c+=[f'tp @s {x}.5 120 1.5',f'!at {x}.5 121.62 1.5',f'say CASE_{name}',f'!use {slot} {x} {120+int(dy)} 0 {face}','say w','say w','!inv']
c.append('say END')
print('|'.join(c))
