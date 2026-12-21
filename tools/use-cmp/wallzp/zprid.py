#!/usr/bin/env python3
# zprid.py log : 場面ごとに、その水路の中（x0-1〜x0+13）のピグリンの位置を、届いた順に（10 回ごと）。最後の位置と y の幅
import sys,re
case=None;tr={}
for line in open(sys.argv[1],errors='replace'):
    m=re.search(r'"\[Alice\] (CASE_\S+)_x(\d+)"',line)
    if m: case=(m.group(1),int(m.group(2))); tr[case]=[]; continue
    m=re.search(r'細かく動いた(?:\(差分\))? minecraft:zombie_pigman 位置=\[([-\d.]+)\S* ([-\d.]+)',line)
    if m and case:
        x,y=float(m.group(1)),float(m.group(2))
        if case[1]-1<=x<=case[1]+13: tr[case].append((x,y))
for (cs,x0),v in tr.items():
    if not v: print('##',cs,'なし'); continue
    print('##',cs,'回',len(v),'最後',v[-1],'y',min(p[1] for p in v),'〜',max(p[1] for p in v))
    print('   x:',' '.join(f'{p[0]-x0:.2f}' for p in v[::10][:20]))
