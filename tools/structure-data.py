#!/usr/bin/env python3
"""構造物の型（data/vanilla/1.26.66/structures.json.gz）を Java 版サーバーの jar の data/minecraft/structure/*.nbt から作る。

統合版の構造物（化石・村・廃坑・遺跡など）は中身がプログラムに埋め込みで、型のファイルが無い。
Java 版と同じ形なので、Java 版の型（ブロックの並び）を使う。

使い方:
  tools/structure-data.py <server-1.21.11.jar（中の jar）> <26.3 の jar> <出力 .json.gz>

- 1.21.11 の型を使い、26.3 にしか無いものを足す。
- 1 つの型: {"size":[x,y,z], "palettes":[[状態, ...], ...], "blocks":[[x,y,z,番号(,nbt)], ...], "entities":[[x,y,z,id,px,py,pz,yaw], ...]}
  状態は "minecraft:名前" か "minecraft:名前[k=v,...]"。nbt はジグソー・宝箱などの中身（JSON にしたもの）。
"""
import gzip, io, json, struct, sys, zipfile


def read_nbt(b):
    f = io.BytesIO(b)

    def rd(fmt):
        return struct.unpack('>' + fmt, f.read(struct.calcsize('>' + fmt)))[0]

    def string():
        n = rd('H')
        return f.read(n).decode('utf-8', 'replace')

    def payload(t):
        if t == 1: return rd('b')
        if t == 2: return rd('h')
        if t == 3: return rd('i')
        if t == 4: return rd('q')
        if t == 5: return rd('f')
        if t == 6: return rd('d')
        if t == 7: return list(f.read(rd('i')))
        if t == 8: return string()
        if t == 9:
            et = rd('b'); n = rd('i')
            return [payload(et) for _ in range(n)]
        if t == 10:
            d = {}
            while True:
                et = rd('b')
                if et == 0: return d
                k = string()
                d[k] = payload(et)
        if t == 11: return [rd('i') for _ in range(rd('i'))]
        if t == 12: return [rd('q') for _ in range(rd('i'))]
        raise ValueError(t)

    t = rd('b')
    string()
    return payload(t)


def state(p):
    # 1.21.11 は Name・Properties、26.x は id・properties
    name = p.get('Name') or p['id']
    props = p.get('Properties') or p.get('properties')
    if props:
        return name + '[' + ','.join(f'{k}={v}' for k, v in sorted(props.items())) + ']'
    return name


def convert(raw):
    n = read_nbt(gzip.decompress(raw))
    pals = n['palettes'] if 'palettes' in n else [n['palette']]
    out = {'size': n['size'], 'palettes': [[state(p) for p in pal] for pal in pals], 'blocks': []}
    for b in n['blocks']:
        e = list(b['pos']) + [b['state']]
        if 'nbt' in b:
            nb = {k: v for k, v in b['nbt'].items() if k != 'id'}
            nb['id'] = b['nbt'].get('id', '')
            e.append(nb)
        out['blocks'].append(e)
    ents = []
    for e in n.get('entities', []):
        # [ブロックの x,y,z, id, 細かい x,y,z, 向き yaw]（位置・向きは placeEntities が回して使う）
        nb = e.get('nbt', {})
        pos = e.get('pos', [0.0, 0.0, 0.0])
        yaw = (nb.get('Rotation') or [0.0])[0]
        ents.append([*e.get('blockPos', [0, 0, 0]), nb.get('id', ''), *[round(float(v), 4) for v in pos], round(float(yaw), 3)])
    if ents:
        out['entities'] = ents
    return out


res = {}
for jar in sys.argv[1:3]:
    z = zipfile.ZipFile(jar)
    for name in z.namelist():
        if name.startswith('data/minecraft/structure/') and name.endswith('.nbt'):
            key = 'minecraft:' + name[len('data/minecraft/structure/'):-4]
            if key not in res:
                res[key] = convert(z.read(name))
raw = json.dumps(res, separators=(',', ':')).encode()
with gzip.open(sys.argv[3], 'wb', 9) as g:
    g.write(raw)
print(sys.argv[3], len(res), 'templates', len(raw), 'bytes')
