import re,sys
tl=0; last={}; vill=set(); t0=None
def ts(ln):
    m=re.search(r'@(\d+):(\d+\.\d+)',ln); return int(m.group(1))*60+float(m.group(2)) if m else None
mark=None
for ln in open(sys.argv[1],errors='replace'):
    m=re.search(r'> say (ROUND \d+|BREAK|SETUP)',ln)
    if m: mark=m.group(1); print('--',mark); continue
    t=ts(ln)
    if t: tl=t
    if mark and t: t0=t; mark=None
    m=re.search(r'出た minecraft:villager_v2 rid=(\d+)',ln)
    if m: vill.add(int(m.group(1))); print('villager',m.group(1))
    m=re.search(r'データ minecraft:villager_v2 rid=(\d+) : (.*)',ln)
    if m:
        rid=int(m.group(1)); v=re.search(r'(?:^| )2=(-?\d+)',m.group(2))
        if rid in vill and v and last.get(rid)!=v.group(1):
            print(' rid',rid,'variant',last.get(rid),'->',v.group(1), 'dt=%.1f'%((tl-t0) if t0 else -1)); last[rid]=v.group(1)
