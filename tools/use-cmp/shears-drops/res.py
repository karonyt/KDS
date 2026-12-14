#!/usr/bin/env python3
# res.py <ログ> → 1 行 1 件: ラベル  落ちた物  [下の段が消えたか/上の段が消えたか]
import sys, re
from collections import defaultdict
items = {}
for l in open("/srv/bulk/work/shears2/items.txt"):
    a = l.split()
    items[int(a[0])] = a[1].replace("minecraft:", "")
def read(f):
    cur = None; got = {}; tf = {}; tcur = None
    for l in open(f, errors="replace"):
        m = re.search(r"> say R (\S+)", l)
        if m:
            cur = m.group(1); got[cur] = defaultdict(int); tf[cur] = []; tcur = None; continue
        if "> say T " in l:
            tcur = cur; continue
        if cur and "物が出た" in l:
            m = re.search(r"id=(-?\d+) 数=(\d+)", l)
            got[cur][items.get(int(m.group(1)), m.group(1))] += int(m.group(2))
        if tcur and "返事" in l and "testforblock" not in l and ("testforblock" in l or "tile" in l or "success" in l):
            pass
        if tcur and l.startswith("[Alice] 返事"):
            if "commands.testforblock" in l:
                tf[tcur].append("o" if "ok=true" in l else "x")
    return got, tf
if __name__ == "__main__":
    g, t = read(sys.argv[1])
    for k in g:
        print(k, dict(g[k]), "".join(t[k]))
