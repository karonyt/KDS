#!/usr/bin/env python3
# rid.py: ログの「ブロック: {x y z} -> rid」を、名前と状態に直して、位置ごとの最後の値を出す
import json,struct,sys,re
D='/srv/bulk/work/wt-fence1573/data/vanilla/1.26.66/dragonfly.json'
def h(name,states):
    d=bytearray([10,0,0,8])
    ws=lambda s: d.extend(struct.pack('<H',len(s.encode()))+s.encode())
    ws('name'); ws(name); d.append(10); ws('states')
    for s in sorted(states,key=lambda s:s['k']):
        t=s['t']
        if t=='string': d.append(8); ws(s['k']); ws(s['v'])
        elif t=='byte': d.append(1); ws(s['k']); d.append(s['v']&255)
        elif t=='int': d.append(3); ws(s['k']); d.extend(struct.pack('<i',s['v']))
    d.append(0); d.append(0)
    x=0x811c9dc5
    for b in d: x=((x^b)*0x01000193)&0xffffffff
    return x
M={}
for b in json.load(open(D))['blocks']:
    st=b['states'] or []
    short=','.join(f"{s['k'].replace('wall_connection_type_','').replace('minecraft:connection_','c_')}={s['v']}" for s in st if s['k'] not in('block_light_level',))
    M[h(b['name'],st)]=b['name'].replace('minecraft:','')+'['+short+']'
if __name__=='__main__':
    last={}
    for line in open(sys.argv[1],errors='replace'):
        m=re.search(r'ブロック: \{?\[?(-?\d+) (-?\d+) (-?\d+)\]?\}? -> (\d+)',line)
        if m:
            p=tuple(map(int,m.group(1,2,3))); last[p]=M.get(int(m.group(4)),m.group(4))
        m=re.search(r'say (CASE_\S+)',line)
        if m and '>' in line: print('##',m.group(1))
    for p in sorted(last): print(p,last[p])
