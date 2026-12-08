import re, sys
from collections import Counter
sys.path.insert(0, '/srv/bulk/work/lobby-karo/bin')
exec(open('/srv/claude-ops/workspace/repos/karo-server/tools/subchunk/cmp-sub.py').read().split('b, k = load')[0])
b, k = load(sys.argv[1]), load(sys.argv[2])
def mat(s):
    if not s: return None
    return [list(map(int, r.split())) for r in re.findall(r'\[([-\d ]+)\]', s)]
def full(e, f):
    # 種類 2/3 のときは全部 16 / -1。4 は H と同じ
    t = e['hm' if f == 'H' else 'rhm']
    if t == '2': return [[16]*16 for _ in range(16)]
    if t == '3': return [[-1]*16 for _ in range(16)]
    if t == '4': return full(e, 'H')
    return mat(e.get(f))
for f in ('H', 'R'):
    c = Counter(); ex = []
    for key in sorted(set(b) & set(k)):
        mb, mk = full(b[key], f), full(k[key], f)
        if mb is None or mk is None: continue
        for z in range(16):
            for x in range(16):
                if mb[z][x] != mk[z][x]:
                    c[(mb[z][x], mk[z][x])] += 1
                    if len(ex) < 12: ex.append((key, x, z, mb[z][x], mk[z][x]))
    print(f, "違うマス（BDS, karo）:", c.most_common(12))
    for e in ex: print("  ", e)
pc = Counter()
for key in sorted(set(b) & set(k)):
    pb, pk = b[key].get('P'), k[key].get('P')
    if pb and pk and pb != pk:
        i = next((i for i in range(min(len(pb), len(pk))) if pb[i] != pk[i]), min(len(pb), len(pk)))
        pc[(len(pb), len(pk))] += 1
        if sum(pc.values()) <= 3: print("P", key, "最初の違い", i//2, "BDS", pb[i-10:i+60], "karo", pk[i-10:i+60])
print("P の長さ", pc.most_common(5))
