#!/usr/bin/env python3
"""落ちた物が水で流れる様子を測る（fix-item-water-flow 12/14）。
使い方: waterflow.py bds|kds > cmds（KARO_CMDS_FILE に。KARO_ENT_FINE=1 KARO_TS=1 で gt-join-2670 を cmd で）
        waterflow.py res <記録>（場面ごとの位置の並び）
BDS 1.26.70.3 で測った（12/14）: 浮いている物の 1 tick の動きは d' = 0.98×0.99×d + 0.014、
段 6・7 の浅い水では底を d' = 0.588×d + 0.014（落ち着くと 0.034）、氷の上は 0.98×0.98 倍ずつ。
注意: 統合版の setblock water は流れ出さない。flowing_water で置く。
水路は y=99 の床・幅 1（両側ガラス）・水源 x=X。物は上（y=102）のブロックを壊して落とす。"""
import sys, re
def res(path):
    import re
    cur = None; rows = {}
    def ms(t):
        m = re.match(r"(\d+):(\d+)\.(\d+)", t); return (int(m.group(1))*60 + int(m.group(2)))*1000 + int(m.group(3))
    for l in open(path, errors="replace"):
        m = re.search(r"> say CASE_(\S+)", l)
        if m: cur = m.group(1); rows[cur] = []; continue
        if "> say END" in l: cur = None; continue
        m = re.search(r"細かく動いた\s+位置=\[([-\d.]+) ([-\d.]+) ([-\d.]+)\] @(\S+)", l)
        if m and cur:
            rows[cur].append((ms(m.group(4)),) + tuple(float(m.group(i)) for i in (1, 2, 3)))
        m = re.search(r"物が出た: id=\d+ 数=\d+ \[([-\d.]+) ([-\d.]+) ([-\d.]+)\] 速さ=\[([-\d.e]+) ([-\d.e]+) ([-\d.e]+)\]", l)
        if m and cur:
            rows[cur].append(("spawn",) + tuple(float(m.group(i)) for i in range(1, 7)))
    for k, v in rows.items():
        print("==", k, len(v))
        for r in v[:60]:
            print("  ", r)
kind = sys.argv[1]
if kind == "res":
    res(sys.argv[2]); sys.exit()
X, Y = 3000, 100
na, nw = (100, 40) if kind == "bds" else (50, 6)
c = ["gamemode creative", "kill @e[type=!player]"] + ["say a"] * na + ["weather clear", "gamerule dodaylightcycle false", "time set 6000", "gamerule domobspawning false",
     "gamerule doentitydrops true", "gamerule dotiledrops true", f"tp @s {X+6} {Y+8} -6 0 0"] + ["say w"] * nw
def lane(z, floor="stone", steps=False):
    o = [f"fill {X-2} {Y-4} {z-2} {X+16} {Y+4} {z+2} air", f"fill {X-1} {Y-1} {z-1} {X+15} {Y+2} {z+1} glass", f"fill {X} {Y} {z} {X+15} {Y+2} {z} air"]
    if steps:
        for i in range(4):
            o += [f"fill {X+4*i} {Y-1-i} {z} {X+4*i+3} {Y-1-i} {z} {floor}", f"fill {X+4*i} {Y-i} {z} {X+4*i+3} {Y-1} {z} air",
                  f"fill {X+4*i} {Y-2-i} {z-1} {X+4*i+3} {Y-i} {z-1} glass", f"fill {X+4*i} {Y-2-i} {z+1} {X+4*i+3} {Y-i} {z+1} glass", f"fill {X+4*i} {Y-2-i} {z} {X+4*i+3} {Y-2-i} {z} glass"]
    else:
        o += [f"fill {X} {Y-1} {z} {X+15} {Y-1} {z} {floor}"]
    o += [f"setblock {X} {Y} {z} flowing_water"]
    return o
LANES = {"flat": (0, "stone", False), "ice": (6, "packed_ice", False), "slope": (12, "stone", True)}
for n, (z, fl, st) in LANES.items():
    c += lane(z, fl, st)
# 深い水（水源だけの池 3 段）
c += [f"fill {X-1} {Y-5} 17 {X+3} {Y+2} 21 glass", f"fill {X} {Y-4} 18 {X+2} {Y-1} 20 water"]
c += ["say w"] * 30  # 流れが落ち着くまで
cases = [("flat", 0, [0, 1, 3, 6, 7, 8, 10]), ("ice", 6, [1, 4]), ("slope", 12, [1, 5, 9])]
def drop(x, y, z):
    return [f"setblock {x} {y} {z} cobblestone", f"setblock {x} {y} {z} air destroy"]
for n, z, xs in cases:
    for dx in xs:
        c += ["kill @e[type=item]", "say w", f"say CASE_{n}_{dx}"] + drop(X + dx, Y + 2, z) + ["say w"] * 20 + ["say END"]
c += ["kill @e[type=item]", "say w", "say CASE_deep_1"] + [f"setblock {X+1} {Y+1} 19 cobblestone", f"setblock {X+1} {Y+1} 19 air destroy"] + ["say w"] * 20 + ["say END"]
c += ["kill @e[type=item]", f"setblock {X+2} {Y+5} -6 stone", "say CASE_dry_0"] + drop(X + 2, Y + 6, -6) + ["say w"] * 10 + ["say END"]
print("|".join(c))
