import re,collections,sys
def load(p):
    d={};cur=None
    for l in open(p):
        if l.startswith('## '): cur=l[3:].strip(); d[cur]=[]
        elif cur: d[cur].append(l.strip())
    return d
def norm(ev):
    o=[]
    for e in ev:
        if '音 disappeared' in e or '音 reappeared' in e: continue
        if e.startswith('ブロック [') and not e.startswith('ブロック [0 120 0]'): continue   # 流れた水・隣の件
        if e.startswith('出た '): e=' '.join(e.split()[:2])
        if e.startswith('音 spawn') or e.startswith('音 flop') or e.startswith('音 takeoff') or e.startswith('音 bow.hit') or e.startswith('音 land') or e.startswith('音 launch'): e=re.sub(r'\[.*?\] ','',e)
        if e.startswith('出来事 2002') or e.startswith('出来事 2009'): e=re.sub(r'\[.*?\]','',e)
        o.append(e)
    return sorted(set(o))
b=load('disp-b.txt'); k=load('disp-k.txt')
common=[n for n in b if n in k]
diff=[n for n in common if norm(b[n])!=norm(k[n])]
print(len(common),'件中 違い',len(diff))
g=collections.defaultdict(list)
for n in diff:
    nb,nk=norm(b[n]),norm(k[n])
    g[(tuple(x for x in nb if x not in nk), tuple(x for x in nk if x not in nb))].append(n)
for (kb,kk),ns in sorted(g.items(), key=lambda x:-len(x[1])):
    print(len(ns), ns[:50] if len(ns)>8 else ns); print('   B:',[re.sub(r'(Items:\[\]|BlockEntityVersion:0) ?','',x)[:150] for x in kb]); print('   K:',[x[:150] for x in kk])
