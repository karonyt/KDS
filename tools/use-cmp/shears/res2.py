import sys,re
cur=None;mode=None;out={}
for l in open(sys.argv[1],errors='replace'):
  m=re.search(r'> say ([RD]) (\S+)',l)
  if m: mode,cur=m.group(1),m.group(2); continue
  if cur and '返事' in l and ('testforblock' in l or 'clear' in l):
    if mode=='R': out[cur]=('壊れた' if 'ok=true' in l else '残る')
    else:
      n=re.search(r'\[Alice (\d+)\]|\[(\d+)',l); out[cur]+=' 拾った:'+(l.split('返事',1)[1].strip()[:70])
    cur=None
for k,v in out.items(): print(k,v)
