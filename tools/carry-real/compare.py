#!/usr/bin/env python3
"""carry-real の見比べ。compare.py <run の場所> <on|off>
A（送り元で持たせた品）と B（hunterdungeon に着いた品）・D（Earth へ戻った品）を、持ち物の枠ごとに見比べる。
x（そのほかの NBT）はほどいて比べる。地図の番号（map_uuid・map_name_index）は違ってよく、その番号の地図の中身（colors）が同じかを見る。"""
import json, re, struct, sys, os

def rd(path, tag):
    out = {}
    for line in open(path, encoding='utf-8', errors='replace'):
        m = re.search(r'carryreal: ([ABD]) (inv\d+|eq\w+) (\{.*\})\s*$', line)
        if m and m.group(1) == tag:
            out[m.group(2)] = json.loads(m.group(3))
    return out

class Rd:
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
    r = Rd(b); t = r.u('b'); r.str(); return r.val(t)

def maps_in(v, out):
    if isinstance(v, dict):
        for k, x in v.items():
            if k == 'map_uuid': out.append(x)
            else: maps_in(x, out)
    elif isinstance(v, list):
        for x in v: maps_in(x, out)

def strip_maps(v):
    # 入れ物の中の品の Block（置けるブロックの形）は KDS が書き足す（中身は同じ）ので見ない
    if isinstance(v, dict): return {k: ('MAP' if k in ('map_uuid', 'map_name_index') else strip_maps(x)) for k, x in v.items() if not (k == 'Block' and 'Slot' in v)}
    if isinstance(v, list): return [strip_maps(x) for x in v]
    return v

def norm(d):
    d = dict(d); ids = []
    if 'x' in d:
        x = root(bytes.fromhex(d['x'])); maps_in(x, ids); d['x'] = strip_maps(x)
    return d, ids

def colors(path):
    return root(open(path, 'rb').read())['colors']

def diff(a, b, pre=''):
    out = []
    for k in sorted(set(a) | set(b)):
        if a.get(k) == b.get(k): continue
        if isinstance(a.get(k), dict) and isinstance(b.get(k), dict): out += diff(a[k], b[k], pre + k + '.')
        else: out.append(f'{pre}{k}: {json.dumps(a.get(k), ensure_ascii=False)[:160]} → {json.dumps(b.get(k), ensure_ascii=False)[:160]}')
    return out

R, mode = sys.argv[1], sys.argv[2]
A = rd(os.environ.get('A_LOG', f'{R}/A.log'), 'A'); Bd = rd(f'{R}/B.log', 'B'); D = rd(f'{R}/D.log', 'D') if os.path.exists(f'{R}/D.log') else {}
allok = True
for name, other, mdir in (('A → B', Bd, f'{R}/wB/maps'), ('B → A', D, f'{R}/wA/maps')):
    print(f'== {name}（{mode}）送り元 {len(A)} 品・行き先 {len(other)} 品')
    for k in sorted(A, key=lambda k: (k[:2], int(k[3:]) if k[3:].isdigit() else 0, k)):
        na, ida = norm(A[k])
        if k not in other:
            print(f'  NG {k} {A[k]["t"]}: 行き先に無い'); allok = False; continue
        nb, idb = norm(other[k])
        d = diff(na, nb); note = ''
        if not d and ida:
            for x, y in zip(ida, idb):
                pb = f'{mdir}/map_{y}.dat'
                if not os.path.exists(pb): d.append(f'地図 {x}→{y} の中身が無い'); continue
                if colors(f'{R}/wA/maps/map_{x}.dat') != colors(pb): d.append(f'地図 {x}→{y} の中身が違う')
                else: note += f' 地図{x}→{y}'
        print(f'  {"OK" if not d else "NG"} {k} {A[k]["t"]}{" aux=" + str(A[k].get("m")) if A[k].get("m") else ""} 数={A[k].get("n")}{note}')
        for x in d: print(f'       {x}')
        if d: allok = False
    for k in sorted(set(other) - set(A)): print(f'  ?? {k} 行き先だけにある {other[k]["t"]}')
print('全部 OK' if allok else 'NG あり')
