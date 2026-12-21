#!/usr/bin/env python3
# plan.py <fortress-areas.txt> <名前の頭> <1 回の BDS の人数の上限> <出す所>
#
# 移る前のワールドの要塞（fortress-areas.txt の「A cx cz 下y 上y」を 2 チャンク以内でつないだ塊）ごとに、
# BDS で湧き場所を数える計画を作る（12/19 wither）。
# - 立つ場所: 塊の箱（1 チャンク広げる）を 128 ブロックおきの格子で覆う。どの湧き場所も、いちばん近い人から横 91 以内。
#   高さは要塞の部品の高さの真ん中（チャンクごとの (下+上)/2 の中央値）。12/19 の試しで、天井の上（y=128）に立つと
#   要塞の 28 チャンクのうち 9 チャンクでしか湧かなかった（人と同じ高さの範囲でしか湧かないらしい。理由は確かめていない）。
# - 数える範囲（D）: 塊の箱を 2 チャンク広げた中で、チャンクの真ん中がいちばん近い人から横 88 以内のもの。
# - 写す範囲: 塊の箱を 8 チャンク広げる（湧くチャンクのまわりも読み込まれるように）。
# - 1 回の BDS に入れる要塞は、人数の合計が上限までになるようにまとめる。
# 出力: <出す所>/plan.txt（karo-world subset-multi の計画）と <出す所>/fortresses.json
import json, os, sys

areas, head, cap, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
A = {}
for l in open(areas):
    v = l.split()
    if v and v[0] == "A":
        A[(int(v[1]), int(v[2]))] = (int(v[3]), int(v[4]))
seen, clusters = set(), []
for c in sorted(A):
    if c in seen:
        continue
    st, g = [c], []
    seen.add(c)
    while st:
        x = st.pop()
        g.append(x)
        for dx in range(-2, 3):
            for dz in range(-2, 3):
                y = (x[0] + dx, x[1] + dz)
                if y in A and y not in seen:
                    seen.add(y)
                    st.append(y)
    clusters.append(sorted(g))
forts = []
for i, g in enumerate(clusters):
    xs = [c[0] for c in g]
    zs = [c[1] for c in g]
    bx0, bx1, bz0, bz1 = (min(xs) - 1) * 16, (max(xs) + 2) * 16 - 1, (min(zs) - 1) * 16, (max(zs) + 2) * 16 - 1
    nx = max(1, -(-(bx1 - bx0 + 1) // 128))
    nz = max(1, -(-(bz1 - bz0 + 1) // 128))
    pos = []
    for ix in range(nx):
        for iz in range(nz):
            px = bx0 + (bx1 - bx0 + 1) * (2 * ix + 1) // (2 * nx)
            pz = bz0 + (bz1 - bz0 + 1) * (2 * iz + 1) // (2 * nz)
            pos.append((px, pz))
    D = []
    for cx in range(min(xs) - 2, max(xs) + 3):
        for cz in range(min(zs) - 2, max(zs) + 3):
            mx, mz = cx * 16 + 8, cz * 16 + 8
            if any((mx - px) ** 2 + (mz - pz) ** 2 <= 88 * 88 for px, pz in pos):
                D.append((cx, cz))
    ys = sorted((A[c][0] + A[c][1]) // 2 for c in g)
    py = ys[len(ys) // 2]
    forts.append({"id": f"{head}-{i:03d}", "y": py, "chunks": len(g), "box": [min(xs), min(zs), max(xs), max(zs)], "players": pos, "D": D})
# まとめる
batches, cur, n = [], [], 0
for f in forts:
    k = len(f["players"])
    if cur and n + k > cap:
        batches.append(cur)
        cur, n = [], 0
    cur.append(f)
    n += k
if cur:
    batches.append(cur)
os.makedirs(out, exist_ok=True)
with open(os.path.join(out, "plan.txt"), "w") as p:
    for bi, b in enumerate(batches):
        for f in b:
            f["batch"] = f"{head}-b{bi:03d}"
            x0, z0, x1, z1 = f["box"]
            p.write(f'{f["batch"]} {x0 - 8} {z0 - 8} {x1 + 8} {z1 + 8}\n')
json.dump(forts, open(os.path.join(out, "fortresses.json"), "w"))
print(f"要塞 {len(forts)}・人 {sum(len(f['players']) for f in forts)}・BDS の回 {len(batches)}・数えるチャンク {sum(len(f['D']) for f in forts)}", file=sys.stderr)
