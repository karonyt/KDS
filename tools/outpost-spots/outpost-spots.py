#!/usr/bin/env python3
# outpost-spots.py <rawtag 0x77 の出力（地上・次元 0）> <出す表>
# 前哨基地の湧き場所の表（outpost-spots.txt）。tools/fortress-spots/aabb.py と同じ読み方で "minecraft:pillager_outpost" の
# 部品の箱（印 0）をチャンクで切った箱ごとに真ん中の 1 列。高さは箱の y0〜y1+18（wiki: 下の床から 18 ブロックまで）
import struct, sys

def parse(b):
    # 形（資源1・4・5 の記録で確かめた）: u32 1, u32 名前の数 K, K 回 { u32 番号, u16 長さ, 名前 }, u32 箱の数 N,
    # N 回 { u32 箱番号, i32 x0 y0 z0 x1 y1 z1 }, そのあと箱ごとの記録。前哨基地などの記録は { 箱番号, 名前番号, -3, 印 }。
    # 名前が 2 つ以上のチャンク（イグルーと同じチャンクなど）で、ほかの構造物の記録の形が違うので、-3 を目印に拾う
    o = 0
    def u():
        nonlocal o
        v = struct.unpack_from("<i", b, o)[0]; o += 4; return v
    u()
    names = {}
    for _ in range(u()):
        i = u()
        L = struct.unpack_from("<H", b, o)[0]; o += 2
        names[i] = b[o:o + L].decode(); o += L
    boxes = {}
    for _ in range(u()):
        i = u(); boxes[i] = struct.unpack_from("<6i", b, o); o += 24
    owner, flags = {}, {}
    for q in range(o, len(b) - 15, 4):
        bi, ni, k, fl = struct.unpack_from("<iiii", b, q)
        if k == -3 and bi in boxes and ni in names and fl in (0, 1):
            owner[bi] = ni; flags[bi] = fl
    out = {}
    for bi, ni in owner.items():
        out.setdefault(names[ni], ({}, {}))
        out[names[ni]][0][bi] = boxes[bi]; out[names[ni]][1][bi] = flags[bi]
    return [(n, bx, fl) for n, (bx, fl) in out.items()]

S, D, bad, n_out = {}, set(), 0, 0
for l in open(sys.argv[1]):
    cx, cz, _, h = l.split(); cx, cz = int(cx), int(cz)
    try:
        recs = parse(bytes.fromhex(h))
    except Exception:
        bad += 1; continue
    for name, boxes, flags in recs:
        if name != "minecraft:pillager_outpost":
            continue
        D.add((cx, cz))
        for i, (x0, y0, z0, x1, y1, z1) in boxes.items():
            if flags.get(i, 0) == 1:
                continue
            x, z = int((x0 + x1) / 2), int((z0 + z1) / 2)
            if (x >> 4, z >> 4) != (cx, cz):
                continue
            lo, hi = S.get((x, z), (y0, y1))
            S[(x, z)] = (min(lo, y0), max(hi, y1, y0 + 18))
with open(sys.argv[2], "w") as f:
    f.write("# 前哨基地の湧き場所（outpost-spots.py。古い LevelDB の tag 0x77 から）\n")
    for (x, z), (a, b) in sorted(S.items()):
        f.write(f"S {x} {z} {a} {b}\n")
    for cx, cz in sorted(D):
        f.write(f"D {cx} {cz}\n")
print(f"湧き場所 {len(S)} 列・チャンク {len(D)}・読めない記録 {bad}", file=sys.stderr)
