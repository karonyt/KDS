#!/usr/bin/env python3
"""cmp.py の出力（show.sh を通したもの）から、B と K が同じ中身の行の組（小数の丸め・音の付帯文字列）を落として、残った差だけ出す"""
import re, sys
blocks = []; cur = None
for l in sys.stdin:
    l = l.rstrip().replace(' ent=":"', ' ent=""')
    if l.startswith('== ') or l.startswith('同じ'):
        cur = [l]; blocks.append(cur)
    elif cur is not None:
        cur.append(l)
def key(s):
    s = re.sub(r' data=-?\d+ ent="[^"]*"', '', s[5:]) if '--nodata' in sys.argv else s[5:]
    return re.sub(r'(\d+\.\d{2})\d+', r'\1', s)
for b in blocks:
    B = [x for x in b[1:] if x.startswith('  B')]; K = [x for x in b[1:] if x.startswith('  K')]
    kb = {key(x) for x in B}; kk = {key(x) for x in K}
    rest = [x for x in B if key(x) not in kk] + [x for x in K if key(x) not in kb]
    if b[0].startswith('同じ') or rest:
        print(b[0][:150])
        for x in rest: print(x[:210])
