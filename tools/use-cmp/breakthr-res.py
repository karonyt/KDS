#!/usr/bin/env python3
import sys,re,collections
AIR="3690217760"
def load(path):
    cur=None; res=collections.OrderedDict()
    for l in open(path,errors="replace"):
        m=re.search(r"> say CASE_(-?\d+)_(\w+)_(\d+)",l)
        if m: cur=(int(m.group(1)),m.group(2),int(m.group(3))); res[cur]=False; continue
        if cur is None: continue
        if re.search(r"> say END",l): cur=None; continue
        mb=re.search(r"ブロック: \[3002 100 3002\] -> (\d+)",l)
        if mb and mb.group(1)==AIR: res[cur]=True
    return res
def thr(res):
    t={}
    for (h,b,n),ok in res.items():
        k=(h,b)
        t.setdefault(k,None)
        if ok and t[k] is None: t[k]=n
    return t
a=[thr(load(p)) for p in sys.argv[1:]]
for k in a[0]:
    vals=[x.get(k) for x in a]
    print(k, vals, "" if len(set(vals))==1 else "  <-- 違い")
