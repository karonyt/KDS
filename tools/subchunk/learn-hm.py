# BDS の SubChunk（中身と高さの地図）から、ブロックごとに高さの地図に数えるかを割り出す
import re, sys, struct
from collections import defaultdict
exec(open('/srv/claude-ops/workspace/repos/karo-server/tools/subchunk/cmp-sub.py').read().split('b, k = load')[0])
def mat(s):
    if not s: return None
    return [list(map(int, r.split())) for r in re.findall(r'\[([-\d ]+)\]', s)]
def full(e, f):
    t = e['hm' if f == 'H' else 'rhm']
    if t == '2': return [[16]*16 for _ in range(16)]
    if t == '3': return [[-1]*16 for _ in range(16)]
    if t == '4': return full(e, 'H')
    return mat(e.get(f))
def varu(b, i):
    v = s = 0
    while True:
        c = b[i]; i += 1; v |= (c & 0x7f) << s; s += 7
        if c < 0x80: return v, i
def vari(b, i):
    v, i = varu(b, i); return (v >> 1) ^ -(v & 1), i
def decode(hexs):
    b = bytes.fromhex(hexs); i = 3; n = b[1]; layers = []
    for _ in range(n):
        h = b[i]; i += 1; bits = h >> 1
        if bits == 0:
            p, i = vari(b, i); layers.append(([0]*4096, [p & 0xffffffff])); continue
        per = 32 // bits; nw = (4096 + per - 1) // per
        words = struct.unpack_from('<%dI' % nw, b, i); i += 4*nw
        pn, i = vari(b, i); pal = []
        for _ in range(pn):
            p, i = vari(b, i); pal.append(p & 0xffffffff)
        idx = [(words[j // per] >> ((j % per) * bits)) & ((1 << bits) - 1) for j in range(4096)]
        layers.append((idx, pal))
    return layers
d = load(sys.argv[1])
air = int(sys.argv[2])
yes = {'H': defaultdict(int), 'R': defaultdict(int)}; no = {'H': defaultdict(int), 'R': defaultdict(int)}
for key, e in d.items():
    if e['res'] != '1' or not e.get('P'): continue
    layers = decode(e['P'])
    for f in ('H', 'R'):
        m = full(e, f)
        if m is None: continue
        for x in range(16):
            for z in range(16):
                v = m[z][x]
                for ly in range(15, -1, -1):
                    j = (x << 8) | (z << 4) | ly
                    for li, (idx, pal) in enumerate(layers[:1]):
                        r = pal[idx[j]] if idx[j] < len(pal) else None
                        if r is None or r == air: continue
                        if v == 16: continue
                        if ly == v - 1: yes[f][r] += 1
                        elif ly >= v: no[f][r] += 1
for f in ('H', 'R'):
    for r in sorted(set(yes[f]) | set(no[f])):
        print(f"{f} {yes[f][r]} {no[f][r]} -> {r}")
