#!/usr/bin/env python3
"""apicmp.py: out/api-bds.json と out/api-kds.json（ItemProbe の api）を比べる。KDS に余分な名前は、アドオンの「あるか」の判定を変える"""
import json
B=json.load(open('/srv/bulk/work/s4pd/out/api-bds.json')); K=json.load(open('/srv/bulk/work/s4pd/out/api-kds.json'))
for mod in ['server','ui']:
    b,k=B[mod],K[mod]
    if isinstance(b,str) or isinstance(k,str): print(mod,b if isinstance(b,str) else '',k if isinstance(k,str) else ''); continue
    print(f'== {mod}: BDS {len(b)} / KDS {len(k)}')
    print('  KDS だけ:',sorted(set(k)-set(b)))
    print('  BDS だけ:',sorted(set(b)-set(k)))
    extra=[];miss=[]
    for n in sorted(set(b)&set(k)):
        x,y=b[n],k[n]
        if x[0]!=y[0]: extra.append((n,'型',x[0],y[0])); continue
        if x[0]=='f':
            for i,lab in ((1,'static'),(2,'proto')):
                e=sorted(set(y[i])-set(x[i])); m=sorted(set(x[i])-set(y[i]))
                if e: extra.append((n,lab,e))
                if m: miss.append((n,lab,m))
            if x[3]!=y[3]: extra.append((n,'親',x[3],y[3]))
        elif x[0]=='o':
            e=sorted(set(y[1])-set(x[1])); m=sorted(set(x[1])-set(y[1]))
            if e: extra.append((n,'列挙',e))
            if m: miss.append((n,'列挙',m))
    print('  -- KDS に余分',len(extra));  [print('   ',str(z)[:300]) for z in extra]
    print('  -- KDS に無い',len(miss)); [print('   ',str(z)[:220]) for z in miss]
