#!/usr/bin/env python3
"""capture-bds dump の結果 2 つ（BDS と karo-server）を、ブロック・アイテム・クリエイティブ・レシピの項目ごとに比べる。

使い方: compare.py <BDS の dump フォルダ> <karo-server の dump フォルダ>
"""
import sys, json, re, collections


def parse(s):
    i = 0
    def val():
        nonlocal i
        c = s[i]
        if c == '{':
            i += 1
            d = {}
            if s[i] == '}':
                i += 1
                return d
            while True:
                j = i
                # キー（JSON 文字列）
                assert s[i] == '"', s[i:i+40]
                i += 1
                while s[i] != '"':
                    if s[i] == '\\':
                        i += 1
                    i += 1
                i += 1
                k = json.loads(s[j:i])
                assert s[i] == ':'
                i += 1
                d[k] = val()
                if s[i] == ',':
                    i += 1
                    continue
                assert s[i] == '}'
                i += 1
                return d
        if c == '[':
            i += 1
            l = []
            if s[i] == ']':
                i += 1
                return l
            while True:
                l.append(val())
                if s[i] == ',':
                    i += 1
                    continue
                assert s[i] == ']'
                i += 1
                return l
        if c == 's':
            i += 1
            j = i
            i += 1
            while s[i] != '"':
                if s[i] == '\\':
                    i += 1
                i += 1
            i += 1
            return ('s', json.loads(s[j:i]))
        t = c
        i += 1
        m = re.match(r'[-+0-9.eE]+|NaN|Inf', s[i:])
        i += len(m.group(0))
        return (t, float(m.group(0)) if t in 'fd' else int(m.group(0)))
    v = val()
    return v


A, B = sys.argv[1].rstrip('/') + '/', sys.argv[2].rstrip('/') + '/'

def rawlines(p):
    d = {}
    for l in open(p):
        k, v = l.rstrip('\n').split('\t', 1)
        d[k] = v
    return d

def diffkeys(a, b, path=''):
    out = []
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a: out.append(path + '/' + k + ' (karoだけ)')
            elif k not in b: out.append(path + '/' + k + ' (BDSだけ)')
            else: out += diffkeys(a[k], b[k], path + '/' + k)
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            out += diffkeys(x, y, path + '[%d]' % i)
    elif a != b:
        out.append(path + ' BDS=%r karo=%r' % (str(a)[:80], str(b)[:80]))
    return out

print('== ブロック（StartGame BlockProperties）')
ba, bb = rawlines(A + 'dump-blocks.txt'), rawlines(B + 'dump-blocks.txt')
print('BDS %d・karo %d・両方 %d' % (len(ba), len(bb), len(set(ba) & set(bb))))
same = sum(1 for k in ba if k in bb and ba[k] == bb[k])
print('完全に同じ %d' % same)
cnt = collections.Counter(); ex = {}
for k in ba:
    if k in bb and ba[k] != bb[k]:
        for d in diffkeys(parse(ba[k]), parse(bb[k])):
            key = re.sub(r'\[\d+\]', '[]', d.split(' ')[0])
            cnt[key] += 1; ex.setdefault(key, (k, d))
for key, n in cnt.most_common(40):
    print('  %5d %s  例 %s: %s' % (n, key, ex[key][0], ex[key][1][:200]))
print('BDSだけ', [k for k in ba if k not in bb][:10], ' karoだけ', [k for k in bb if k not in ba][:10])

print('== アイテム（ItemRegistry）')
ia, ib = rawlines(A + 'dump-items.txt'), rawlines(B + 'dump-items.txt')
print('BDS %d・karo %d' % (len(ia), len(ib)))
same = sum(1 for k in ia if k in ib and ia[k] == ib[k])
print('完全に同じ %d' % same)
cnt = collections.Counter(); ex = {}
for k in ia:
    if k not in ib: continue
    a, b = ia[k].split('\t'), ib[k].split('\t')
    if a == b: continue
    for i, nm in enumerate(['番号', 'component_based', 'version']):
        if a[i] != b[i]:
            key = nm + ('（スポーンエッグ）' if k.endswith('_spawn_egg') else '')
            cnt[key] += 1; ex.setdefault(key, (k, a[i] + ' → ' + b[i]))
    if a[3] != b[3]:
        for d in diffkeys(parse(a[3]), parse(b[3])):
            key = re.sub(r'\[\d+\]', '[]', d.split(' ')[0])
            cnt[key] += 1; ex.setdefault(key, (k, d))
for key, n in cnt.most_common(40):
    print('  %5d %s  例 %s: %s' % (n, key, ex[key][0], str(ex[key][1])[:200]))

print('== クリエイティブ')
def cr(p):
    gs, its = [], collections.defaultdict(list)
    for l in open(p):
        q = l.rstrip('\n').split('\t')
        if q[0].startswith('G'): gs.append((q[1], q[2], q[3].split(' ')[0]))
        else: its[int(q[1][2:])].append(q[2])
    return gs, its
ga, ia_ = cr(A + 'dump-creative.txt'); gb, ib_ = cr(B + 'dump-creative.txt')
print('グループ BDS %d・karo %d、アイテム BDS %d・karo %d' % (len(ga), len(gb), sum(map(len, ia_.values())), sum(map(len, ib_.values()))))
gsame = sum(1 for i in range(min(len(ga), len(gb))) if ga[i] == gb[i])
print('グループの見出し（category・名前・アイコン）が同じ位置で同じ %d' % gsame)
isame = sum(1 for i in range(min(len(ga), len(gb))) if ia_[i] == ib_[i])
iset = sum(1 for i in range(min(len(ga), len(gb))) if sorted(ia_[i]) == sorted(ib_[i]))
print('中身が順まで同じグループ %d・中身の集合が同じグループ %d' % (isame, iset))
for i in range(max(len(ga), len(gb))):
    a = ga[i] if i < len(ga) else None; b = gb[i] if i < len(gb) else None
    if a != b or ia_[i] != ib_[i]:
        sa = [x.split(' ')[0] for x in ia_[i]]; sb = [x.split(' ')[0] for x in ib_[i]]
        print('  G%d BDS=%s(%d) karo=%s(%d) 集合同じ=%s BDSだけ=%s karoだけ=%s' % (i, a, len(sa), b, len(sb), set(sa) == set(sb), sorted(set(sa) - set(sb))[:5], sorted(set(sb) - set(sa))[:5]))

print('== レシピ（CraftingData の出来上がり。番号は名前に直して比べる）')
try:
    ra = open(A + 'dump-recipes.txt').read().splitlines()
    rb = open(B + 'dump-recipes.txt').read().splitlines()
    ca, cb = collections.Counter(ra), collections.Counter(rb)
    only_a, only_b = ca - cb, cb - ca
    print('BDS %d・karo %d・BDSだけ %d・karoだけ %d' % (len(ra), len(rb), sum(only_a.values()), sum(only_b.values())))
    print('  BDSだけ（名前空間ごと）', dict(collections.Counter(x.split(':')[0] for x in only_a.elements())))
    for x in sorted(only_b)[:10]:
        print('  karoだけ', x)
except FileNotFoundError:
    print('dump-recipes.txt が無い')
