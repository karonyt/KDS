import sys,re
cur=None;res={}
for l in open(sys.argv[1],errors='replace'):
  m=re.search(r'> say R (\S+) (\d+)',l)
  if m: cur=(m.group(1),int(m.group(2))); continue
  if cur and '返事' in l and 'testforblock' in l:
    res.setdefault(cur[0],[]).append(f"{cur[1]}:{'o' if 'ok=true' in l else 'x'}"); cur=None
for k,v in res.items(): print(k," ".join(v))
