#!/usr/bin/env python3
"""karo:carry の試験の見比べ（run.sh から）。compare.py <A.log> <B.log> <A の maps> <B の maps> <on|off> [前の印 後の印（既定 A B）]
- on: 行き先の品（_d）が送り元と同じか。地図の番号（map_uuid）だけは行き先の番号に変わってよく、その地図の中身が送り元と同じかを見る
- off: 今までと同じ（karo:carry を出さない）。落ちた品を並べるだけ"""
import json, re, struct, sys, os

def rd(path, tag):
    out = {}
    for line in open(path, encoding='utf-8', errors='replace'):
        m = re.search(r'carrytest: ([A-D]) (\d+) (\{.*\})\s*$', line)
        if m and m.group(1) == tag:
            out[int(m.group(2))] = json.loads(m.group(3))
    return out

class R:
    def __init__(s, b): s.b, s.i = b, 0
    def take(s, n): v = s.b[s.i:s.i + n]; s.i += n; return v
    def u(s, f): return struct.unpack('<' + f, s.take(struct.calcsize(f)))[0]
    def str(s): return s.take(s.u('H')).decode('utf-8', 'replace')
    def val(s, t):
        if t == 1: return s.u('b')
        if t == 2: return s.u('h')
        if t == 3: return s.u('i')
        if t == 4: return s.u('q')
        if t == 5: return s.u('f')
        if t == 6: return s.u('d')
        if t == 7: return list(s.take(s.u('i')))
        if t == 8: return s.str()
        if t == 9:
            et = s.u('b'); n = s.u('i'); return [s.val(et) for _ in range(n)]
        if t == 10:
            d = {}
            while True:
                tt = s.u('b')
                if tt == 0: return d
                k = s.str(); d[k] = s.val(tt)
        if t == 11: return [s.u('i') for _ in range(s.u('i'))]
        if t == 12: return [s.u('q') for _ in range(s.u('i'))]
        raise ValueError(t)

def root(b):
    r = R(b); t = r.u('b'); r.str(); return r.val(t)

def maps_in(v, out):
    if isinstance(v, dict):
        for k, x in v.items():
            if k == 'map_uuid': out.append(x)
            else: maps_in(x, out)
    elif isinstance(v, list):
        for x in v: maps_in(x, out)

def norm(d):
    d = dict(d)
    ids = []
    if 'x' in d:
        x = root(bytes.fromhex(d['x']))
        maps_in(x, ids)
        s = json.dumps(x, sort_keys=True, ensure_ascii=False)
        s = re.sub(r'"map_uuid": -?\d+', '"map_uuid": "MAP"', s)
        s = re.sub(r'"map_name_index": -?\d+', '"map_name_index": "MAP"', s)
        d['x'] = s
    return json.dumps(d, sort_keys=True, ensure_ascii=False), ids

def colors(path):
    c = root(open(path, 'rb').read())
    return c['colors'], c.get('mapLocked', 0)

ta, tb = (sys.argv[6], sys.argv[7]) if len(sys.argv) > 7 else ('A', 'B')
a, b = rd(sys.argv[1], ta), rd(sys.argv[2], tb)
# アドオンが保存を断った品（karo に品の inventory 部品が無いシュルカー・バンドル。今の karo での本当の動き）
refused = set()
for line in open(sys.argv[1], encoding='utf-8', errors='replace'):
    m = re.search(r'carrytest: ' + ta + r' (\d+) アドオンが断る (.*)$', line)
    if m:
        refused.add(int(m.group(1)))
# karo:carry の上限で運ばない品（mkitems.py の 19 番）
OVER = {19}
ma, mb, mode = sys.argv[3], sys.argv[4], sys.argv[5]
ok = True
print(f'{ta}（送り元）{len(a)} 品・{tb}（行き先）{len(b)} 品（{mode}）')
for i in sorted(a):
    na, ida = norm(a[i])
    if i in refused:
        print(f'  断る {i} {a[i]["t"]}: アドオンが保存を断る（移動そのものが断られる）')
        continue
    if i not in b:
        print(f'  NG {i} {a[i]["t"]}: 行き先に無い'); ok = False; continue
    nb, idb = norm(b[i])
    same = na == nb
    note = ''
    if same and ida:
        for x, y in zip(ida, idb):
            ca, _ = colors(f'{ma}/map_{x}.dat')
            pb = f'{mb}/map_{y}.dat'
            if not os.path.exists(pb):
                same = False; note += f' 地図 {x}→{y} の中身が無い'; continue
            cb, _ = colors(pb)
            if ca != cb:
                same = False; note += f' 地図 {x}→{y} の中身が違う'
            else:
                note += f' 地図 {x}→{y} 中身も同じ'
    if mode == 'on' and i in OVER:
        print(f'  {"NG（運んだ）" if same else "OK（上限で運ばない）"} {i} {a[i]["t"]}')
        ok = ok and not same
    elif mode == 'on':
        print(f'  {"OK" if same else "NG"} {i} {a[i]["t"]}{note}')
        if not same:
            ok = False
            print(f'     A {na}\n     B {nb}')
    else:
        print(f'  {"同じ" if same else "落ちた"} {i} {a[i]["t"]}')
print('OK' if ok else 'NG')
