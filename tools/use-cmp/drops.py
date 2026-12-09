#!/usr/bin/env python3
"""落とす物の点検: 全ブロックを石の床の上に setblock で置き、setblock air destroy で壊して、出たアイテムを BDS と KDS で比べる。

    target/release/karo-worldgen defaults > defaults.txt
    target/release/karo-worldgen items > items.txt
    python3 tools/use-cmp/drops.py gen defaults.txt 2100 30 36 > cmds-bds.txt     # BDS 用（前置き 30・読み込み待ち 36）
    python3 tools/use-cmp/drops.py gen defaults.txt 2100 3 6 > cmds-kds.txt       # KDS 用
      → KARO_CMDS に入れて gt-join-2670 の cmd モードで流す（KARO_CMD_GAP=200。1,300 ブロックで 10 分ほど）
    python3 tools/use-cmp/drops.py check defaults.txt 2100 items.txt bds.log kds.log

- 置く所は 2 ブロックおき・24×24 の 3 段（y=200, 204, 208。それぞれ石の床の上）。出たアイテムの位置から、どのブロックの物かを決める。
- 支えが要る物（たいまつ・作物など）は、置いた時点で落ちることがある（それも同じマスの物として数える）。
- 水・溶岩・火・氷（壊すと水になる）は流れてほかのマスを壊すので外す。randomtickspeed 0・モブは湧かせない。
- 数は乱数のものがある（種・グロウストーンなど）。まず「出るアイテムの種類」が違うものを見る。
- setblock destroy は、道具なしで壊したときと同じとは限らない（BDS は適正な道具で壊した扱い。鉱石も落ちる）。
"""
import re, sys
from collections import defaultdict

mode, path, x0 = sys.argv[1], sys.argv[2], int(sys.argv[3])
SKIP = ("water", "lava", "fire", "ice", "portal", "end_gateway", "moving_block", "piston_arm_collision", "bubble_column", "air", "structure_void", "light_block", "tnt", "allow", "deny", "border_block", "camera", "chemical_heat")
names = []
for l in open(path):
    n = l.split()[0]
    s = n.replace("minecraft:", "")
    if any(s == k or s.startswith(k + "_") or s.endswith("_" + k) or s == "flowing_" + k for k in SKIP) or s.startswith("light_block") or s.startswith("element_") or s.startswith("hard_") or s.startswith("colored_torch") or "chemistry" in s or s in ("underwater_torch", "compound_creator", "lab_table", "material_reducer", "element_constructor", "unknown", "info_update", "info_update2", "reserved6", "client_request_placeholder_block"):
        continue
    names.append(n)
COLS = 24


def cell(i):
    return x0 - 24 + 2 * (i % COLS), 200 + 4 * (i // (COLS * COLS)), -24 + 2 * ((i // COLS) % COLS)


layers = (len(names) + COLS * COLS - 1) // (COLS * COLS)
if mode == "gen":
    na, nw = int(sys.argv[4]), int(sys.argv[5])
    c = ["say a"] * na + ["weather clear", "gamemode creative", "gamerule randomtickspeed 0", "gamerule domobspawning false", "gamerule dotiledrops true", f"tp @s {x0}.5 181 0.5"] + ["say w"] * nw
    c += [f"fill {x0 - 4} 180 -4 {x0 + 4} 180 4 glass", f"tp @s {x0}.5 181 0.5", f"!at {x0}.5 182.62 0.5", f"!use 0 {x0} 180 0 1"] + ["say w"] * 6
    for k in range(layers):
        y = 200 + 4 * k
        c += [f"fill {x0 - 26} {y - 1} -26 {x0 + 24} {y - 1} 24 stone", f"fill {x0 - 26} {y} -26 {x0 + 24} {y + 2} 24 air"]
    c += ["say w"] * 4 + ["say PLACE"]
    for i, n in enumerate(names):
        x, y, z = cell(i)
        c.append(f"setblock {x} {y} {z} {n.replace('minecraft:', '')}")
    c += ["say w"] * 10 + ["say DESTROY"]
    for i, n in enumerate(names):
        x, y, z = cell(i)
        c.append(f"setblock {x} {y} {z} air destroy")
    print("|".join(c + ["say w"] * 10 + ["say END"]))
    sys.exit(0)

items = {}
for l in open(sys.argv[4]):
    a = l.split()
    items[int(a[0])] = a[1].replace("minecraft:", "")
pos = {cell(i): n for i, n in enumerate(names)}


def read(f):
    got = defaultdict(lambda: defaultdict(int))
    fail = set()
    last = None
    for l in open(f, errors="replace"):
        m = re.search(r"> setblock (-?\d+) (-?\d+) (-?\d+) (\S+)", l)
        if m:
            last = (int(m.group(1)), int(m.group(2)), int(m.group(3)), m.group(4))
            continue
        if last and "返事 ok=false" in l and last[3] != "air":
            fail.add(pos.get(last[:3]))
            last = None
            continue
        m = re.search(r"物が出た: id=(-?\d+) 数=(\d+) \[(-?[\d.]+) (-?[\d.]+) (-?[\d.]+)\]", l)
        if not m:
            continue
        x, y, z = float(m.group(3)), float(m.group(4)), float(m.group(5))
        k = (int(x // 1), 200 + 4 * int((y - 199.5) // 4), int(z // 1))
        n = pos.get(k)
        if n:
            got[n][items.get(int(m.group(1)), m.group(1))] += int(m.group(2))
    return got, fail


(b, bf), (k, kf) = read(sys.argv[5]), read(sys.argv[6])
same = kinds = counts = 0
out_kind, out_count = [], []
for n in names:
    if n in bf or n in kf:
        if (n in bf) != (n in kf):
            out_kind.append(f"  置けたかが違う: {n} BDS={'×' if n in bf else '○'} KDS={'×' if n in kf else '○'}")
        continue
    x, y = dict(b.get(n, {})), dict(k.get(n, {}))
    if x == y:
        same += 1
    elif set(x) == set(y):
        counts += 1
        out_count.append(f"  数: {n.replace('minecraft:', '')} BDS={x} KDS={y}")
    else:
        kinds += 1
        out_kind.append(f"  種類: {n.replace('minecraft:', '')} BDS={x} KDS={y}")
print(f"同じ {same}・数だけ違う {counts}・種類が違う {kinds}・置けなかった BDS {len(bf)} / KDS {len(kf)}（全 {len(names)}）")
print("\n".join(out_kind))
print("\n".join(out_count))
