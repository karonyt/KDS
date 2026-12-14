#!/usr/bin/env python3
import sys,re
AIR="3690217760"
for path in sys.argv[1:]:
    print("==",path)
    cur=None; phase=None; broken=set(); left=set(); drops=0; first=None; t0=None
    def ms(l):
        m=re.search(r"@(\d+):(\d+)\.(\d+)$",l)
        return (int(m.group(1))*60+int(m.group(2)))*1000+int(m.group(3)) if m else None
    for l in open(path,errors="replace"):
        l=l.rstrip("\n")
        m=re.search(r"> say CASE_(\S+)",l)
        if m: cur=m.group(1); phase="dig"; broken=set(); left=set(); drops=0; ts=[]; continue
        if cur is None: continue
        if re.search(r"> fill .* air replace basalt",l): phase="left"; continue
        m=re.search(r"> say END_",l)
        if m:
            tt=f"{(ts[-1]-ts[0]) if len(ts)>1 else 0}ms" if ts else "-"
            print(f"{cur}: 掘って消えた {len(broken)}/9・残りをfillで消した {len(left)}・落ちた物 {drops}・最初→最後の消えた時刻差 {tt}"); cur=None; continue
        mb=re.search(r"ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)",l)
        if mb and mb.group(4)==AIR and mb.group(2)=="100" and 3000<=int(mb.group(1))<=3008:
            (broken if phase=="dig" else left).add(int(mb.group(1)))
            if phase=="dig": ts.append(ms(l) or 0)
        if phase=="dig" and re.search(r"物が出た",l): drops+=1
