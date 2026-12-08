# BDS と karo の SubChunk を突き合わせる（真ん中 9 チャンクは中身・高さの地図も）
import re, sys
def load(p):
    d = {}; cur = None; pos = None
    for line in open(p):
        m = re.match(r'\d+ SC \[(-?\d+) (-?\d+) (-?\d+)\]', line)
        if m: pos = tuple(map(int, m.groups())); continue
        m = re.match(r'  E \[(-?\d+) (-?\d+) (-?\d+)\] res=(\d+) len=(\d+) hm=(\d+)/\w+ rhm=(\d+)/\w+', line)
        if m:
            o = tuple(map(int, m.groups()[:3])); k = (pos[0]+o[0], pos[1]+o[1], pos[2]+o[2])
            cur = d[k] = {'res': m[4], 'len': int(m[5]), 'hm': m[6], 'rhm': m[7]}; continue
        m = re.match(r'    ([PHR]) (.*)', line)
        if m and cur is not None: cur[m[1]] = m[2].strip()
    return d
b, k = load(sys.argv[1]), load(sys.argv[2])
common = sorted(set(b) & set(k))
print(f"BDS {len(b)} 個・karo {len(k)} 個・共通 {len(common)} 個")
from collections import Counter
diff = Counter(); ex = {}
for key in common:
    for f in ('res', 'len', 'hm', 'rhm', 'P', 'H', 'R'):
        if b[key].get(f) != k[key].get(f):
            diff[f] += 1; ex.setdefault(f, []).append(key)
print("違い:", dict(diff))
for f, keys in ex.items():
    for key in keys[:int(sys.argv[3]) if len(sys.argv) > 3 else 2]:
        print(f"-- {f} {key}: BDS={str(b[key].get(f))[:300]}\n   karo={str(k[key].get(f))[:300]}  (BDS {b[key]['res']}/{b[key]['len']}/{b[key]['hm']}/{b[key]['rhm']} karo {k[key]['res']}/{k[key]['len']}/{k[key]['hm']}/{k[key]['rhm']})")
