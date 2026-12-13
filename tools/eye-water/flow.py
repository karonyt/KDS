#!/usr/bin/env python3
"""水を含められるブロックと水の流れ方を BDS と KDS で比べる（12/13）。

  flow.py gen <名前...>          probe の台本（| 区切り）。1 回 100 種まで（bot の周りの読み込み範囲に収める）
  flow.py sum <サーバーのログ> <名前...>   名前ごとに TSV（gen と同じ名前の並びを渡す）

1 種につき 2 本の通路（3 マス・床/天井/壁はガラス）を作る:
  入る: 真ん中にブロック・東に流れる水の水源 → 4 秒後に 真ん中（水を含んだか・壊れたか）と 西（水が通り抜けたか）
  出る: 真ん中に水を置いてからブロック（水を含んだ物）・東にガラスを置いて知らせる → 4 秒後に 真ん中と 西（水が漏れ出たか）
見るのは試験パック ohtest の `/scriptevent oh:wl x y z`（block.typeId と isWaterlogged）。
"""
import os, re, sys

CX, CZ, Y = 3000, 800, 100
# 通路の床・天井・壁（KARO_FLOW_WALL=stone なら石。ガラスは支えにならない物があり、BDS では知らせで外れる）
WALL = os.environ.get("KARO_FLOW_WALL", "glass")


def cell(i):
    return CX + (i % 10) * 5, CZ + (i // 10) * 8


def gen(names):
    assert len(names) <= 100
    rows = (len(names) + 9) // 10
    s = ["/gamemode creative @s", "/time set noon", "/weather clear", "/gamerule doweathercycle false",
         f"/tp @s {CX+22} {Y+30} {CZ+rows*4}", f"!pos {CX+22.5} {Y+30} {CZ+rows*4+0.5}", "!wait 2500",
         f"/fill {CX-3} {Y-1} {CZ-2} {CX+50} {Y+1} {CZ+rows*8} {WALL}", "!wait 500"]
    for i, _ in enumerate(names):
        x, z = cell(i)
        s += [f"/fill {x-1} {Y} {z} {x+1} {Y} {z} air", f"/fill {x-1} {Y} {z+4} {x+1} {Y} {z+4} air"]
    s.append("!wait 500")
    for i, n in enumerate(names):
        x, z = cell(i)
        s += [f"/setblock {x} {Y} {z} {n}", f"/setblock {x} {Y} {z+4} water", f"/setblock {x} {Y} {z+4} {n}"]
    s.append("!wait 1000")
    for i, n in enumerate(names):
        x, z = cell(i)
        s += [f"/setblock {x+1} {Y} {z} flowing_water", f"/setblock {x+1} {Y} {z+4} {WALL}"]
    s.append("!wait 4000")
    for i, n in enumerate(names):
        x, z = cell(i)
        s += [f"/scriptevent oh:wl {x} {Y} {z}", f"/scriptevent oh:wl {x-1} {Y} {z}", f"/scriptevent oh:wl {x} {Y} {z+4}", f"/scriptevent oh:wl {x-1} {Y} {z+4}"]
    s += ["!wait 1500", "!say 終わり"]
    return "|".join(s)


def summ(log, names):
    wl = {}
    for l in open(log, encoding="utf-8", errors="replace"):
        m = re.search(r"WL (-?\d+) (-?\d+) (-?\d+) (\S+) (\S+)", l)
        if m:
            wl[(int(m.group(1)), int(m.group(2)), int(m.group(3)))] = (m.group(4).replace("minecraft:", ""), m.group(5))
    def w(p):
        t, b = wl.get(p, ("?", "?"))
        return t + ("+水" if b == "true" else "")
    print("block\t入る:真ん中\t入る:西\t出る:真ん中\t出る:西")
    for i, n in enumerate(names):
        x, z = cell(i)
        print("\t".join([n, w((x, Y, z)), w((x - 1, Y, z)), w((x, Y, z + 4)), w((x - 1, Y, z + 4))]))


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["gen"]:
        print(gen(a[1:]))
    elif a[:1] == ["sum"]:
        summ(a[1], a[2:])
    else:
        print(__doc__)
