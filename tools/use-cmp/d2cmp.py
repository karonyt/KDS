#!/usr/bin/env python3
"""disp2.py res の結果 2 つ（BDS・KDS）を場面ごとに比べる。  d2cmp.py bds.txt kds.txt"""
import re, sys
def load(p):
    d = {}; cur = None
    for l in open(p):
        if l.startswith('## '):
            cur = l[3:].strip(); d[cur] = []
        elif cur:
            l = l.strip()
            if '型: 3=uint8' in l or l.startswith('出来事 rid=N event=') or l.startswith('ノックバック') or 'campfire.crackle' in l or l.startswith('ブロックエンティティ'):
                continue
            if re.match(r'音 (splash|undefined|bow.hit|mob\.|land|fizz|swim)', l) and 'ent=""' not in l:
                continue
            l = re.sub(r'返事 ok=false commands.testforblock.failed.tile \[\d+ 120 0 %tile\.([a-z_.]*)\.name.*', r'今のブロック \1', l)
            l = re.sub(r'返事 ok=true commands.testforblock.success.*', '今のブロック air', l)
            l = re.sub(r'(細かく \S+ 位置=)\[([-\d.]+) ([-\d.]+) ([-\d.]+)\]', lambda m: f"{m.group(1)}[{float(m.group(2)):.1f} {float(m.group(3)):.1f} {float(m.group(4)):.1f}]", l)
            l = re.sub(r'(音 \S+ )\[([-\d.]+) ([-\d.]+) ([-\d.]+)\]', lambda m: f"{m.group(1)}[{float(m.group(2)):.2f} {float(m.group(3)):.2f} {float(m.group(4)):.2f}]", l)
            d[cur].append(l)
    return d
b = load(sys.argv[1]); k = load(sys.argv[2])
same = 0
for n in b:
    if n not in k:
        print('##', n, '（KDS に無い）'); continue
    sb, sk = set(b[n]), set(k[n])
    if sb == sk:
        same += 1; continue
    print('##', n)
    for x in sorted(sb - sk): print('   B', x[:150])
    for x in sorted(sk - sb): print('   K', x[:150])
print('同じ', same, '/', len(b))
