#!/usr/bin/env python3
# ana.py log : 場面ごとに、柵（x, 100..101, z）の最後の状態と、置いた隣
import sys,re
sys.path.insert(0,'/srv/bulk/work/fence1573-cmp')
from rid import M
cases=[];last={}
for line in open(sys.argv[1],errors='replace'):
    m=re.search(r'say (CASE_\S+)',line)
    if m and m.group(1) not in cases: cases.append(m.group(1))
    m=re.search(r'ブロック: \{?\[?(-?\d+) (-?\d+) (-?\d+)\]?\}? -> (\d+)',line)
    if m:
        p=tuple(map(int,m.group(1,2,3))); last[p]=M.get(int(m.group(4)),m.group(4))
def short(v):
    m=re.match(r'(\w+)\[(.*)\]',v)
    if not m: return v
    on=[k[2:] for k,_,x in (s.partition('=') for s in m.group(2).split(',')) if k.startswith('c_') and x=='1']
    return 'conn='+('+'.join(on) or '-')
for cs in cases:
    m=re.search(r'_x(-?\d+)_z(-?\d+)$',cs); x,z=int(m.group(1)),int(m.group(2))
    r=[]
    for y in (100,101):
        v=last.get((x,y,z))
        if v and 'fence' in v and 'gate' not in v: r.append(f'y{y}:{short(v)}')
        elif v and ('wall' in v or 'pane' in v): r.append(f'y{y}:{v}')
    print(cs.rsplit('_x',1)[0], ' '.join(r) or '(柵なし)')
