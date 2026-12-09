#!/usr/bin/env python3
# 使い方: cmp.py <BDS の norm> <KDS の norm> — 件ごとに、BDS だけ（B）・KDS だけ（K）の行を出す
import sys
def load(f):
    d={}; k=None
    for l in open(f):
        if l.startswith('== '): k=l[3:].strip(); d[k]=[]
        else: d[k].append(l.rstrip())
    return d
b=load(sys.argv[1]); k=load(sys.argv[2])
same=[n for n in b if b[n]==k.get(n)]
print('同じ:',len(same),' '.join(same))
for n in b:
    if b[n]!=k.get(n):
        print('==',n)
        for l in b[n]:
            if l not in k.get(n,[]): print('  B'+l[:230])
        for l in k.get(n,[]):
            if l not in b[n]: print('  K'+l[:230])
