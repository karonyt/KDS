#!/usr/bin/env python3
"""flow.py の結果 2 つ（BDS・KDS）の食い違いを出す。流れる水の名前（BDS は water、KDS は flowing_water）はそろえて比べる。
  flowcmp.py <BDS の flow.tsv> <KDS の flow.tsv> [--names]   --names なら食い違った名前だけ"""
import sys
def rd(f):
    return {l.split("\t")[0]: [c.replace("flowing_water", "water") for c in l.rstrip("\n").split("\t")[1:]] for l in open(f) if not l.startswith("block\t")}
a, b = rd(sys.argv[1]), rd(sys.argv[2])
for n, x in a.items():
    y = b.get(n)
    if y is None or x == y:
        continue
    if "--names" in sys.argv:
        print(n)
    else:
        print(f"{n}\tBDS {'|'.join(x)}\tKDS {'|'.join(y)}")
