#!/usr/bin/env python3
"""クッションのいる所にブロックを置いたとき、どのブロックなら壊れるか（BDS）: 16×16 のクッションを召喚して 1 つずつ別のブロックを置く。
python3 cushin.py <名前の一覧> <say a の数> <say w の数> > cmds.txt ／ 結果: python3 cushin.py <名前の一覧> res <記録>"""
import sys,re
names=[l.strip() for l in open(sys.argv[1]) if l.strip()]
X,Z,N=4600,0,16
def cell(i): return X+(i%256)%N, Z+(i%256)//N
if sys.argv[2]=='res':
    batch=-1; died={}; failed=set(); cur=None
    for l in open(sys.argv[3],errors='replace'):
        m=re.search(r'> say BATCH_(\d+)',l)
        if m: batch=int(m.group(1)); continue
        m=re.search(r'> setblock (\d+) 120 (\d+) (\S+)',l)
        if m: cur=m.group(3); continue
        if cur and '返事' in l:
            if 'ok=false' in l: failed.add(cur)
            cur=None
        m=re.search(r'音 death \[(\d+)\.5 120\.12\S* (\d+)\.5\]',l)
        if m and batch>=0:
            i=batch*256+(int(m.group(2))-Z)*N+(int(m.group(1))-X)
            if i<len(names): died[names[i]]=1
    for n in names: print(n, '壊れる' if n in died else ('置けない' if n in failed else '残る'))
    sys.exit()
na,nw=int(sys.argv[2]),int(sys.argv[3])
c=['say a']*na+['weather clear','gamerule dodaylightcycle false','gamerule randomtickspeed 0','gamerule domobspawning false','gamerule dotiledrops false','gamemode creative',f'tp @s {X+8} 123 {Z+8}']+['say w']*nw
for b in range((len(names)+255)//256):
    part=names[b*256:(b+1)*256]
    c+=[f'fill {X} 119 {Z} {X+15} 119 {Z+15} glass',f'fill {X} 119 {Z} {X+15} 119 {Z+15} stone',f'fill {X} 120 {Z} {X+15} 122 {Z+15} air','kill @e[type=cushion]','kill @e[type=item]',f'tp @s {X+8} 123 {Z+8}','say w','say w',f'say BATCH_{b}']
    for i,n in enumerate(part):
        x,z=cell(i); c.append(f'summon cushion {x} 120 {z}')
    for i,n in enumerate(part):
        x,z=cell(i); c.append(f'setblock {x} 120 {z} {n}')
    c+=['say w']*56+['say END']
c+=[f'fill {X} 120 {Z} {X+15} 122 {Z+15} air','kill @e[type=cushion]','kill @e[type=item]','say w','say END']
print('|'.join(c))
