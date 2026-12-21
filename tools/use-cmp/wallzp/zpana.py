#!/usr/bin/env python3
# zpana.py log : 場面ごとに、ゾンビピグリンの位置の流れ（0.5 秒ごと）と y の最小・最大
import sys,re
case=None;t0=None;rows={}
def ts(line):
    m=re.search(r'(\d\d):(\d\d)\.(\d\d\d)\s*$',line)
    return None
for line in open(sys.argv[1],errors='replace'):
    m=re.search(r'"\[Alice\] (CASE_\S+)"',line)
    if m: case=m.group(1); rows[case]=[]; continue
    m=re.search(r'細かく動いた(?:\(差分\))? (\S*zombie_pigman\S*) 位置=\[([-\d.]+)(?:\(\w+\))? ([-\d.]+)(?:\(\w+\))? ([-\d.]+)',line)
    if m and case:
        x,y,z=map(float,m.group(2,3,4)); rows[case].append((x,y,z))
for cs,r in rows.items():
    x0=int(cs.rsplit('_x',1)[1])
    r=[p for p in r if x0-2<=p[0]<=x0+13]
    if not r: print(cs,'なし'); continue
    ys=[p[1] for p in r]
    print(f'{cs}: n={len(r)} y最小={min(ys):.3f} y最大={max(ys):.3f} x最初={r[0][0]:.2f} x最後={r[-1][0]:.2f} x最大={max(p[0] for p in r):.2f}')
    step=max(1,len(r)//25)
    print('   ', ' '.join(f'({p[0]-x0:.2f},{p[1]-100:.2f})' for p in r[::step]))
