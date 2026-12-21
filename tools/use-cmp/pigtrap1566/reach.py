# out-*.log から、試しごとに置いたゾンビピグリン（出たP）が傷（event 2）・死（3）を受けたかを出す
import re,sys
trial=None; rid=None; spawn=None; res=[]; cur=None
pos={}
for l in open(sys.argv[1]):
    m=re.search(r'> say 試し (.*)',l)
    if m:
        if cur: res.append(cur)
        cur={'t':m.group(1),'rid':None,'hurt':0,'dead':0,'at':None,'hurtpos':None}; continue
    if cur is None: continue
    m=re.search(r'出たP minecraft:zombie_pigman rid=(\d+) 位置=\[([-\d. ]+)\]',l)
    if m and cur['rid'] is None and abs(float(m.group(2).split()[0])-2501.5)<0.01:
        cur['rid']=m.group(1); pos[m.group(1)]=m.group(2)
    m=re.search(r'細かく動いた\S* \S+ rid=(\d+) 位置=\[(.*)\]',l)
    if m: pos[m.group(1)]=m.group(2)
    m=re.search(r'出来事 rid=(\d+) event=(\d+)',l)
    if m and m.group(1)==cur['rid']:
        if m.group(2)=='2':
            if cur['hurt']==0: cur['hurtpos']=pos.get(cur['rid'])
            cur['hurt']+=1
        if m.group(2)=='3': cur['dead']+=1
if cur: res.append(cur)
for c in res: print(c['t'], 'rid',c['rid'],'傷',c['hurt'],'死',c['dead'],'最初の傷の位置',c['hurtpos'])
