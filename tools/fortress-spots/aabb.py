#!/usr/bin/env python3
# aabb.py <rawtag の出力> <出す表> [ほかの表（見本など）...]
#
# 移る前の BDS ワールドのチャンクの tag 0x77 の記録から、ネザー要塞の湧き場所の表（fortress-spots.txt）を作る（12/19 wither）。
# 入力は `karo-world rawtag <db> 1 77 <大きな数>` の出力（「cx cz 長さ 16進」）。
#
# 0x77 の形（資源1 の記録を読んで確かめた。版や名前の正式なものは確かめていない）:
#   u32 構造物の数 K、K 回 { u32 ?, u32 ?, u16 名前の長さ, 名前（"minecraft:fortress" など）, u32 箱の数 N,
#                           N 回 { u32 番号, i32 x0 y0 z0 x1 y1 z1 }（チャンクで切った箱。両端を含む）,
#                           u32 0, u32 M, M 回 { u32 番号, u32, u32, u32 印 } }
#   印が 1 の箱は構造物全体の範囲（チャンクいっぱい）で、湧き場所にはならない。印が 0 の箱が部品。
#   ※ 構造物が 2 つ以上のチャンクで、上の形のどこで区切るかは確かめていない（読み切れない記録は数えて知らせる）
# 湧き場所 = 部品の箱の真ん中 ((x0+x1)/2, (z0+z1)/2。合計が奇数なら大きい方。12/26 BDS 1.26.70.3 bp/KaroFo1: 正と負の座標の 47 か所が全部合った。
# 12/19 は「0 の方へ切り捨て」で、負の座標の見本しか無かったので、正の座標の表が 1 マス小さい方へずれていた）。BDS で数えた報告者の要塞（資源1 -1300,-1765 など）で、
# 見本の湧き場所と全部一致した（12/19）。高さは箱の y0-8〜y1（KDS は上から下へ床を探す）。
# BDS で数えた 3 要塞（s1-014・015・016）では、0x77 のあるチャンクの湧きは全部この表の場所だった。ただし BDS は 0x77 の
# 無い隣のチャンクにも湧かせた（全体の約 2 割）。そのチャンクはこの表に入らない（理由は確かめていない）。
# 要塞の箱があるチャンクは全部「D」にする（表で数えたチャンク。KDS は表の湧き場所だけを使う）。
import struct, sys


def parse(b):
    o = 0

    def u():
        nonlocal o
        v = struct.unpack_from("<i", b, o)[0]
        o += 4
        return v

    out = []
    k = u()
    for _ in range(k):
        u(); u()
        L = struct.unpack_from("<H", b, o)[0]
        o += 2
        name = b[o:o + L].decode()
        o += L
        n = u()
        boxes = {}
        for _ in range(n):
            i = u()
            boxes[i] = struct.unpack_from("<6i", b, o)
            o += 24
        z = u()
        m = u()
        flags = {}
        for _ in range(m):
            i = u(); u(); u()
            flags[i] = u()
        out.append((name, boxes, flags))
    if o != len(b):
        raise ValueError(f"余り {len(b) - o} バイト")
    return out


S, D, bad, names = {}, set(), [], {}
for l in open(sys.argv[1]):
    cx, cz, n, h = l.split()
    cx, cz = int(cx), int(cz)
    try:
        recs = parse(bytes.fromhex(h))
    except Exception as e:
        bad.append((cx, cz, str(e)))
        continue
    for name, boxes, flags in recs:
        names[name] = names.get(name, 0) + 1
        if name != "minecraft:fortress":
            continue
        D.add((cx, cz))
        for i, (x0, y0, z0, x1, y1, z1) in boxes.items():
            if flags.get(i, 0) == 1:
                continue
            x, z = (x0 + x1 + 1) >> 1, (z0 + z1 + 1) >> 1
            if (x >> 4, z >> 4) != (cx, cz):
                bad.append((cx, cz, f"箱の真ん中がチャンクの外 {x} {z}"))
                continue
            # BDS は箱の下より低い床にも湧かせた（12/19 資源1 で、箱 y66〜72 の列に y60 で湧いた。最大で 6 下）。下を 8 広げる
            lo, hi = S.get((x, z), (y0 - 8, y1))
            S[(x, z)] = (min(lo, y0 - 8), max(hi, y1))
# ほかの表（見本）を足す
for fn in sys.argv[3:]:
    for l in open(fn):
        v = l.split()
        if v and v[0] == "S":
            k = (int(v[1]), int(v[2]))
            lo, hi = S.get(k, (int(v[3]), int(v[4])))
            S[k] = (min(lo, int(v[3])), max(hi, int(v[4])))
            D.add((k[0] >> 4, k[1] >> 4))
        elif v and v[0] == "D":
            D.add((int(v[1]), int(v[2])))
with open(sys.argv[2], "w") as o:
    for (x, z), (lo, hi) in sorted(S.items()):
        o.write(f"S {x} {z} {lo} {hi}\n")
    for c in sorted(D):
        o.write(f"D {c[0]} {c[1]}\n")
print(f"{sys.argv[2]}: 構造物 {names}・S {len(S)}・D {len(D)}・読めない {len(bad)} {bad[:5]}", file=sys.stderr)
