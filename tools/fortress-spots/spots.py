#!/usr/bin/env python3
# spots.py <中心x> <中心z> <半径（ブロック）> <gt-join fortcap の記録>... > fortress-spots.txt の行
#
# 移る前のワールドの要塞の湧き場所を、BDS 1.26.70.3 で数えた記録から作る（12/19 wither）。
# 統合版の要塞のモブ（構造物の湧き）は、ブロックの北西の角（x・z が整数）に湧く（minecraft.wiki Nether_Fortress）。
# ふつうの湧き（チャンクの湧き）は真ん中（x.5 ±0.01）なので、x・z が整数の AddActor だけを拾う。
# 出力: 「S x z 下y 上y」（列。y は湧いた高さの最小−5〜最大+4。19 マスの橋の箱が床の下 5・上 4 なので。推測）と、
#       「D cx cz」（数えた範囲＝中心から半径の中のチャンク。湧き場所が 0 のチャンクも、数えたしるしに書く）。
# BDS は tick-distance を大きく（10 など）して、要塞のまん中に 1 人立たせ、モブを消し続けて 10 分ほど数える。
import re, sys

cx, cz, rad = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
mobs = ("minecraft:blaze", "minecraft:wither_skeleton", "minecraft:skeleton", "minecraft:magma_cube", "minecraft:zombie_pigman")
pat = re.compile(r"AddActor rid=\d+ (\S+) pos=\[(\S+) (\S+) (\S+)\]")
cols = {}
for f in sys.argv[4:]:
    for l in open(f):
        m = pat.search(l)
        if not m or m.group(1) not in mobs:
            continue
        x, y, z = float(m.group(2)), float(m.group(3)), float(m.group(4))
        if x != int(x) or z != int(z):
            continue
        k = (int(x), int(z))
        lo, hi = cols.get(k, (999, -999))
        cols[k] = (min(lo, int(y)), max(hi, int(y)))
for (x, z), (lo, hi) in sorted(cols.items()):
    print(f"S {x} {z} {lo - 5} {hi + 4}")
for gx in range((cx - rad) >> 4, ((cx + rad) >> 4) + 1):
    for gz in range((cz - rad) >> 4, ((cz + rad) >> 4) + 1):
        mx, mz = gx * 16 + 8, gz * 16 + 8
        if (mx - cx) ** 2 + (mz - cz) ** 2 <= rad * rad:
            print(f"D {gx} {gz}")

# 12/19 の使い方（karonsub2）:
#   1. 古いワールドの一部を写す: karo-world subset <古い db> <新しい db> 1 cx0 cz0 cx1 cz1（level.dat も写す）
#   2. BDS 1.26.70.3（difficulty=hard・tick-distance=10）で開き、偽クライアントを入れて op、
#      KARO_CMDS="execute in nether run tp @s <要塞のまん中>|effect @s resistance 99999 255 true|...|kill @e[type=!player] を 15 秒おき"
#      gt-join-2670 http://127.0.0.1:<port> <名前> 620 fortcap > 記録（tools/gt-join-2670/fortcap.go）
#   3. spots.py <まん中x> <まん中z> 96 記録 > <ワールド>/fortress-spots.txt（何か所か数えたら行をつなげる）
