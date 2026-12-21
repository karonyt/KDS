#!/usr/bin/env python3
# merge.py <出す表> <表>...
# survey.py の回ごとの表（と見本の表）を 1 つにまとめる（12/19 wither）。
# 同じ列（x z）の S は高さの範囲を広げて 1 行に、D は重複を除く。KDS が読む形（nether_spawn.rs の parse_spots）のまま。
import sys

S, D = {}, set()
for fn in sys.argv[2:]:
    for l in open(fn):
        v = l.split()
        if not v:
            continue
        if v[0] == "S":
            k = (int(v[1]), int(v[2]))
            lo, hi = int(v[3]), int(v[4])
            if k in S:
                lo, hi = min(lo, S[k][0]), max(hi, S[k][1])
            S[k] = (lo, hi)
        elif v[0] == "D":
            D.add((int(v[1]), int(v[2])))
# S のあるチャンクは必ず D にも入れる（数えたチャンクとして扱う）
for x, z in S:
    D.add((x >> 4, z >> 4))
with open(sys.argv[1], "w") as o:
    for (x, z), (lo, hi) in sorted(S.items()):
        o.write(f"S {x} {z} {lo} {hi}\n")
    for cx, cz in sorted(D):
        o.write(f"D {cx} {cz}\n")
print(f"{sys.argv[1]}: S {len(S)}・D {len(D)}・湧き場所のあるチャンク {len({(x >> 4, z >> 4) for x, z in S})}", file=sys.stderr)
