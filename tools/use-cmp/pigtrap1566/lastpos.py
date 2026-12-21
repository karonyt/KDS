import re,sys,collections
pos={};ty={}
stop=sys.argv[2] if len(sys.argv)>2 else None
for l in open(sys.argv[1]):
    m=re.search(r'出たP (\S+) rid=(\d+) 位置=\[([-\d.]+) ([-\d.]+) ([-\d.]+)',l)
    if m: ty[m.group(2)]=m.group(1); pos[m.group(2)]=[float(m.group(i)) for i in (3,4,5)]; continue
    m=re.search(r'細かく動いた(?:\(差分\))? (\S+) rid=(\d+) 位置=\[([-\d.]+)\((\w+)\) ([-\d.]+)\((\w+)\) ([-\d.]+)\((\w+)\)',l)
    if m:
        r=m.group(2); ty[r]=m.group(1); old=list(pos.get(r,[None]*3))
        for i,(v,ok) in enumerate([(m.group(3),m.group(4)),(m.group(5),m.group(6)),(m.group(7),m.group(8))]):
            if ok=='true': old[i]=float(v)
        pos[r]=old; continue
    m=re.search(r'細かく動いた (\S+) rid=(\d+) 位置=\[([-\d.]+) ([-\d.]+) ([-\d.]+)',l)
    if m: ty[m.group(2)]=m.group(1); pos[m.group(2)]=[float(m.group(i)) for i in (3,4,5)]
    m=re.search(r'出来事 rid=(\d+) event=3',l)
    if m: pos.pop(m.group(1),None)
    if stop and stop in l: break
c=collections.Counter()
for r,p in pos.items():
    if 'pigman' in ty.get(r,'') and p[0] and 2500<p[0]<2505 and -3229<p[2]<-3220: c[(round(p[1],2), round(p[2],2))]+=1
print(sorted(c.items()))
