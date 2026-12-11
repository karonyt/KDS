#!/usr/bin/env python3
"""apichain.py <KDS の server.log>: ItemProbe の api を取り出し、親クラスまで含めて BDS（out/api-bds.json）と名前を比べる。
KDS の内部の親（EComp など）で途切れる分は、BDS の親の名前で補う"""
import json,re,sys
parts={}
for l in open(sys.argv[1],errors='replace'):
    m=re.search(r"IPROBE (api) (\d+) (.*)$",l.rstrip("\n"))
    if m: parts.setdefault(m.group(1),{})[int(m.group(2))]=m.group(3)
K=json.loads("".join(parts['api'][i] for i in sorted(parts['api'])))
json.dump(K,open('/srv/bulk/work/s4pd/out/api-kds.json','w'))
B=json.load(open('/srv/bulk/work/s4pd/out/api-bds.json'))
for mod in B:
    b,k=B[mod],K[mod]
    def chain(d,c,alt=None):
        s=set(); n=0
        while n<20:
            if c in d and d[c][0]=='f': s|=set(d[c][1])|set(d[c][2]); c=d[c][3]
            elif alt and c not in d: return s|chain(alt,alt_par)
            else: break
            n+=1
        return s
    for c in sorted(b):
        if c not in k: print(mod,c,'KDS に無い'); continue
        x,y=b[c],k[c]
        if x[0]=='o':
            ex=[n for n in y[1] if n not in x[1] and not n.startswith('_')]; mi=[n for n in x[1] if n not in y[1]]
            if (ex or mi) and x[1]: print(mod,c,'列挙 余分',ex[:20],'無い',mi[:10])
        elif x[0]=='f':
            kb=chain(b,c)
            kk=chain(k,c)
            # KDS の親が表に無い（内部の親）なら、BDS の親の名前を足す
            p=y[3]; 
            if p and p not in k and x[3] in b: kk|=chain(b,x[3])
            ex=sorted(n for n in kk-kb if not n.startswith('_')); mi=sorted(kb-kk)
            if ex or mi: print(mod,c,'余分',ex,'無い',mi)
            if x[3]!=y[3] and y[3] in k: print(mod,c,'親',x[3],'/',y[3])
