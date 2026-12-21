#!/usr/bin/env python3
# zpts.py log : 場面ごとに 1 秒ごとのピグリン・ゴーレムの位置（場面の始まりからの秒）
import sys,re
case=None;t0=None;out={}
def sec(s):
    m,x=s.split(':');return int(m)*60+float(x)
for line in open(sys.argv[1],errors='replace'):
    m=re.search(r'"\[Alice\] (CASE_\S+)"',line)
    if m: case=m.group(1); t0=None; out[case]={}; continue
    m=re.search(r'細かく動いた(?:\(差分\))? (\S+) 位置=\[([-\d.]+)\S* ([-\d.]+)\S* ([-\d.]+)\S*\] @(\d\d:\d\d\.\d+)',line)
    if m and case:
        t=sec(m.group(5)); t0=t0 or t
        k=(m.group(1).replace('minecraft:',''), int((t-t0)*2)/2)
        out[case][k]=tuple(map(float,m.group(2,3,4)))
for cs,d in out.items():
    print('##',cs)
    for ty in sorted(set(k[0] for k in d)):
        if ty in('cow','chicken','pig','sheep'): continue
        print('  ',ty,' '.join(f'{k[1]:.1f}s:({v[0]:.2f},{v[1]:.2f})' for k,v in sorted(d.items()) if k[0]==ty))
