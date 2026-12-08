#!/usr/bin/env python3
# cmp.py bds.raw karo.raw : コマンドごとに出力を並べ、違うものだけ出す。
import sys, re
def load(p):
    d = {}; cur = None
    for l in open(p, errors='replace'):
        l = l.rstrip('\n')
        if l.startswith('### '):
            m = re.match(r'### (\d+) (.*)', l)
            if not m: continue
            cur = int(m.group(1)); d[cur] = [m.group(2), []]
        elif cur is not None and re.match(r'  [=~]', l):
            d[cur][1].append(l)
    return d
a, b = load(sys.argv[1]), load(sys.argv[2])
n = 0
for k in sorted(set(a) | set(b)):
    x = a.get(k, ['?', []]); y = b.get(k, ['?', []])
    if x[1] != y[1]:
        n += 1
        print(f'### {k} {x[0]}')
        for l in x[1]: print('  B' + l[1:])
        for l in y[1]: print('  K' + l[1:])
print(f'違い {n} / {len(a)}', file=sys.stderr)
