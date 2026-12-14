#!/usr/bin/env python3
import sys
sys.path.insert(0, "/srv/bulk/work/shears2")
from res import read
b, bt = read(sys.argv[1]); k, kt = read(sys.argv[2])
same = 0
for lab in b:
    if lab not in k:
        print("KDS に無い", lab); continue
    x, y = dict(b[lab]), dict(k[lab])
    bx, ky = "".join(bt[lab]), "".join(kt[lab])
    if x == y and bx == ky: same += 1
    else: print(f"{lab:40} BDS={x} {bx}  KDS={y} {ky}")
print("同じ", same, "/", len(b))
