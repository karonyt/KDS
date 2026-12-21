#!/usr/bin/env python3
# ana.py log : 場面ごとに y>=100 のブロックの最後の状態
import sys,re
sys.path.insert(0,'/tmp/claude-1001/s/543327062880/scratchpad/wallzp/w')
from rid import M
cases=[];last={}
for line in open(sys.argv[1],errors='replace'):
    m=re.search(r'"\[Alice\] (CASE_\S+)"',line)
    if m: cases.append(m.group(1))
    m=re.search(r'ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)',line)
    if m:
        p=tuple(map(int,m.group(1,2,3))); last[p]=M.get(int(m.group(4)),m.group(4))
for cs in cases:
    x=int(cs.rsplit('_x',1)[1])
    print('##',cs)
    for p in sorted(last,key=lambda p:(p[1],p[2],p[0])):
        if x-2<=p[0]<=x+4 and p[1]>=100 and not last[p].startswith('air'):
            print('  ',p,last[p])
