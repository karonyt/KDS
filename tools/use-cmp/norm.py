#!/usr/bin/env python3
# 使い方: norm.py <gt-join の記録> — CASE ごとに、起きたこと（変わったブロック・出来事・音・ブロックエンティティ・手の物・出た物）を並べ替えて出す
import sys,re
lines=[re.sub(r' @[0-9:.]+$','',re.sub(r'^\[Alice\] ','',l.rstrip('\n'))) for l in open(sys.argv[1],errors='replace')]
# 件 → 列（CASE の次の !use から）
xs={}; cur=None
for l in lines:
    m=re.match(r'> say CASE_(\S+)',l)
    if m: cur=m.group(1); continue
    mu=re.match(r'> !use \d+ (-?\d+) ',l)
    if mu and cur and cur not in xs: xs[cur]=int(mu.group(1))
keep=re.compile(r'出来事|音 |ブロックエンティティ|ホットバー 2:|物が出た|出た |看板を開く|入れ物|開い')
drop=re.compile(r'mob\.warning|音 spawn|音 step|音 ambient|音 land|音 fall|音 hit|音 attack|出来事\(場所\) 3001|falling_block|campfire\.crackle|出来事 rid')
cur=None; out={}; order=[]; known={}
for l in lines:
    mb=re.match(r'ブロック: \[(-?\d+) (-?\d+) (-?\d+)\] -> (\d+)',l)
    if mb:
        pos=tuple(int(mb.group(i)) for i in (1,2,3)); rid=mb.group(4)
        changed=known.get(pos, rid if rid in ("3690217760","2150698529") else None)!=rid; known[pos]=rid
        if cur and changed and abs(pos[0]-xs.get(cur,10**9))<=1 and abs(pos[2])<=1 and 119<=pos[1]<=124:
            out[cur].append(f'ブロック [{pos[0]-xs[cur]:+d} {pos[1]} {pos[2]}] -> {rid}')
        continue
    m=re.match(r'> say CASE_(\S+)',l)
    if m:
        cur=m.group(1); out[cur]=[]; order.append(cur); continue
    if l.startswith('> say END'): cur=None
    if cur is None or l.startswith('> '): continue
    if keep.search(l) and not drop.search(l):
        cx=xs.get(cur)
        mp=re.search(r'\[(-?\d+)(?:\.\d+)? ',l) or re.search(r'x:(-?\d+)',l)
        if ('音 ' in l or 'ブロックエンティティ' in l or '出来事(場所)' in l) and mp and cx is not None and abs(int(mp.group(1))-cx)>1: continue
        l=re.sub(r'BlockEntityVersion:\d+ ','',l)
        l=re.sub(r'rid=\d+','rid=N',l)
        l=re.sub(r'(物が出た: id=-?\d+ 数=\d+).*',r'\1',l)
        l=re.sub(r'nbt=map\[Damage:0\]','nbt=map[]',l)
        # 窓の番号は開いた回数で変わる・小数は 2 桁まで（float の誤差）
        l=re.sub(r'(窓|window)=\d+',r'\1=N',l)
        l=re.sub(r'(-?\d+\.\d{2})\d+',r'\1',l)
        if cx is not None: l=re.sub(r'\[%d(\.\d+)? '%cx,lambda m:'[X%s '%(m.group(1) or ''),l).replace(f'x:{cx} ','x:X ')
        out[cur].append(l[:240])
for k in order:
    print('== '+k)
    for l in sorted(set(out[k])): print('  '+l)
