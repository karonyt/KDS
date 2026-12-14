# !seq ごとに、その後（次のコマンドまで）に届いた対象の位置の UpdateBlock の数
import sys,re
cur=None;cnt={}
for l in open(sys.argv[1],errors='replace'):
  m=re.search(r'> (!seq .*|setblock .*|fill .*)',l)
  if m:
    cur=m.group(1)[:40] if m.group(1).startswith('!seq') else None
    if cur: cnt.setdefault(cur,[0,set()])
    continue
  if cur and 'ブロック:' in l:
    m=re.search(r'\[(-?\d+) (-?\d+) (-?\d+)\]',l)
    if m and m.group(3)=='20002': cnt[cur][0]+=1; cnt[cur][1].add((m.group(1),m.group(2)))
for k,(n,ps) in cnt.items(): print(n,len(ps),k)
